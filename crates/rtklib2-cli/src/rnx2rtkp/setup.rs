// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! From an option set to the values that the run over files takes.

use std::io::Write;
use std::path::Path;

use rtklib2_core::post::{PostMethod, PostOptions};
use rtklib2_formats::antex::{AntennaFile, AntennaSetup, read_antenna_file};
use rtklib2_formats::options::{OptionSet, OptionValue};
use rtklib2_formats::status::StatusLevel;
use rtklib2_stream::post_files::{BasePosition, PostData, PostOutput};

use super::args::Config;
use crate::version_text;

/// The keys of the files that the options name and that a run reads as data. An
/// output must not be one of them.
const DATA_FILE_KEYS: [&str; 8] = [
    "file-satantfile",
    "file-rcvantfile",
    "file-staposfile",
    "file-geoidfile",
    "file-ionofile",
    "file-dcbfile",
    "file-eopfile",
    "file-blqfile",
];

/// The keys of the antenna types, rover then base.
pub(super) const ANTENNA_TYPE_KEYS: [&str; 2] = ["ant1-anttype", "ant2-anttype"];

/// The text of a key that holds a text or one word of a list.
fn word<'a>(set: &'a OptionSet, key: &str) -> &'a str {
    match set.get(key) {
        Some(OptionValue::Text(text)) => text,
        Some(OptionValue::Choice { name, .. }) => name,
        _ => "",
    }
}

/// Where the base position of a relative run comes from (`ant2-postype`). A single
/// point run does not use it.
///
/// # Errors
///
/// A relative run with a position of `llh` or `xyz` that gives none, or with
/// `posfile` and no station file.
pub(super) fn base_position(set: &OptionSet, single: bool) -> Result<BasePosition, &'static str> {
    Ok(match word(set, "ant2-postype") {
        "llh" | "xyz" => match set.base_position() {
            Some(position) => BasePosition::Given(position),
            None if single => BasePosition::MeanOfSinglePoints,
            None => return Err("no base position: ant2-pos1, ant2-pos2 and ant2-pos3 give none"),
        },
        "posfile" => match word(set, "file-staposfile") {
            "" if !single => return Err("no station file: file-staposfile is empty"),
            name => BasePosition::StationFile(name.to_owned()),
        },
        "rinexhead" => BasePosition::Header,
        _ => BasePosition::MeanOfSinglePoints,
    })
}

/// Where the rover position of a run in the mode `fixed` comes from
/// (`ant1-postype`). `None`: the run is in another mode.
///
/// # Errors
///
/// A position of `llh` or `xyz` that gives none, or `posfile` with no station
/// file.
pub(super) fn rover_source(set: &OptionSet) -> Result<Option<BasePosition>, &'static str> {
    if word(set, "pos1-posmode") != "fixed" {
        return Ok(None);
    }
    Ok(Some(match word(set, "ant1-postype") {
        "llh" | "xyz" => match set.rover_position() {
            Some(position) => BasePosition::Given(position),
            None => return Err("no rover position: ant1-pos1, ant1-pos2 and ant1-pos3 give none"),
        },
        "posfile" => match word(set, "file-staposfile") {
            "" => return Err("no station file: file-staposfile is empty"),
            name => BasePosition::StationFile(name.to_owned()),
        },
        "rinexhead" => BasePosition::Header,
        _ => BasePosition::MeanOfSinglePoints,
    }))
}

/// The form of the `.pos` file and its header, and the level of the status file.
/// `separator` is that of `-s`, which stands over that of the option file.
pub(super) fn output(set: &OptionSet, separator: Option<&str>) -> PostOutput {
    let mut output = PostOutput::default();
    output.pos = set.pos_options().0;
    if let Some(separator) = separator {
        output.pos.separator = separator.to_owned();
    }
    output.program = version_text();
    output.header = set.writes_header();
    output.status = match word(set, "out-outstat") {
        "state" => Some(StatusLevel::State),
        "residual" => Some(StatusLevel::Residual),
        _ => None,
    };
    output
}

/// The files that no output may name besides the inputs: the option files and the
/// data files that the options name.
pub(super) fn protected(config: &Config, set: &OptionSet) -> Vec<String> {
    let named = DATA_FILE_KEYS
        .into_iter()
        .map(|key| word(set, key))
        .filter(|path| !path.is_empty() && Path::new(path).exists())
        .map(str::to_owned);
    config.option_files.iter().cloned().chain(named).collect()
}

/// The antennas of `file-rcvantfile` for a run that names an antenna type. `None`:
/// the run names none, and the file is not read. With no file name the list is
/// empty. The notes of the reader about receiver antennas go to `messages`: the run
/// does not use the satellite antennas of this file.
///
/// # Errors
///
/// A file that cannot be read.
pub(super) fn antenna_file(
    set: &OptionSet,
    messages: &mut dyn Write,
) -> Result<Option<AntennaFile>, String> {
    if ANTENNA_TYPE_KEYS
        .iter()
        .all(|key| word(set, key).is_empty())
    {
        return Ok(None);
    }
    let path = word(set, "file-rcvantfile");
    if path.is_empty() {
        return Ok(Some(AntennaFile::default()));
    }
    let file =
        read_antenna_file(path).map_err(|error| format!("file open error: {path}: {error}"))?;
    for note in file.notes.iter().filter(|note| !note.satellite) {
        let _ = writeln!(messages, "{path}: {note}");
    }
    Ok(Some(file))
}

/// Puts the antennas of the types into the options of a relative run, with the
/// headers of the observation files for the type `*`, and says which type has no
/// calibration; `output` is the start of that line. Gives the set-ups of a
/// relative run, rover then base.
pub(super) fn set_antennas(
    set: &OptionSet,
    data: &PostData,
    file: &AntennaFile,
    output: &str,
    options: &mut PostOptions,
    messages: &mut dyn Write,
) -> Option<[AntennaSetup; 2]> {
    let PostMethod::Relative(rtk) = &mut options.method else {
        return None;
    };
    let (with, setups, _) =
        set.rtk_options_with_antennas(&data.rover_station, &data.base_station, file);
    rtk.antenna_rover = with.antenna_rover;
    rtk.antenna_base = with.antenna_base;
    for (key, setup) in ANTENNA_TYPE_KEYS.iter().zip(&setups) {
        if setup.matched.is_some() || word(set, key).is_empty() {
            continue;
        }
        let receiver = if key.starts_with("ant1") {
            "rover"
        } else {
            "base"
        };
        let asked = match setup.asked.as_str() {
            "" => "the antenna (the header names none)",
            asked => asked,
        };
        let _ = writeln!(
            messages,
            "{output}{receiver}: no calibration of {}: only the antenna delta is used",
            asked.escape_debug()
        );
    }
    Some(setups)
}
