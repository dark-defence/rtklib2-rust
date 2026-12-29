// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! From an option set to the values that the run over files takes.

use std::fs::File;
use std::io::{BufReader, Write};
use std::path::Path;

use rtklib2_core::post::{PostMethod, PostOptions};
use rtklib2_core::rtk::RtkOptions;
use rtklib2_core::tides::OceanLoading;
use rtklib2_core::time::Time;
use rtklib2_formats::antex::{AntennaFile, AntennaSetup, read_antenna_file};
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::options::{OptionSet, OptionValue};
use rtklib2_formats::status::StatusLevel;
use rtklib2_stream::post_files::{BasePosition, PostData, PostOutput};
use rtklib2_stream::product_files::{product_paths, read_earth_orientation};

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

/// Whether a tide of the options is on.
fn tides_on(rtk: &RtkOptions) -> bool {
    rtk.tides.solid || rtk.tides.ocean || rtk.tides.pole
}

/// The ERP files that the runs of a relative call with tides read, for the starts of their
/// spans. A path with `*` or key words hides them from the check of the outputs, so they
/// are protected by name. A path that gives no list adds nothing: the run names it.
pub(super) fn tide_files(
    set: &OptionSet,
    options: &PostOptions,
    starts: impl Iterator<Item = Option<Time>>,
) -> Vec<String> {
    let path = word(set, "file-eopfile");
    match &options.method {
        PostMethod::Relative(rtk) if tides_on(rtk) && !path.is_empty() => starts
            .flat_map(|start| product_paths(path, start, &[".erp", ".ERP"]).unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    }
}

/// Puts the Earth orientation records of `file-eopfile` and the ocean loading values of
/// `file-blqfile` into the options of a relative run with tides; `start` is that of the
/// span of the run and `output` the start of each line about this output.
///
/// The files are read only for a tide that is on. What they do not give is named on
/// `messages`, and the run goes on without it (KD-RX10).
pub(super) fn set_tides(
    set: &OptionSet,
    start: Option<Time>,
    data: &PostData,
    output: &str,
    options: &mut PostOptions,
    messages: &mut dyn Write,
) {
    let PostMethod::Relative(rtk) = &mut options.method else {
        return;
    };
    if !tides_on(rtk) {
        return;
    }
    set_earth_orientation(
        word(set, "file-eopfile"),
        start,
        data,
        output,
        rtk,
        messages,
    );
    if !rtk.tides.ocean {
        return;
    }
    let path = word(set, "file-blqfile");
    for (receiver, station, loading) in [
        ("rover", &data.rover_station, &mut rtk.ocean_loading_rover),
        ("base", &data.base_station, &mut rtk.ocean_loading_base),
    ] {
        *loading = ocean_loading(path, &station.marker_name, receiver, output, messages);
    }
}

fn set_earth_orientation(
    path: &str,
    start: Option<Time>,
    data: &PostData,
    output: &str,
    rtk: &mut RtkOptions,
    messages: &mut dyn Write,
) {
    if !path.is_empty() {
        match read_earth_orientation(path, start) {
            Ok(files) => {
                if let Some((name, reason)) = &files.failed {
                    let _ = writeln!(messages, "{output}{name}: ERP file not readable: {reason}");
                }
                rtk.tides.earth_orientation = files.table;
            }
            Err(error) => {
                let _ = writeln!(messages, "{output}{path}: ERP file not readable: {error}");
            }
        }
    }
    let records = rtk.tides.earth_orientation.records();
    let (Some(first), Some(last)) = (records.first(), records.last()) else {
        let _ = writeln!(
            messages,
            "{output}tides: no ERP data: UT1-UTC is 0 and there is no pole tide"
        );
        return;
    };
    let day = |time: Time| time.gps_to_utc().to_mjd();
    let early = data
        .rover
        .first()
        .is_some_and(|e| day(e.time) < first.mjd - 1.0);
    let late = data
        .rover
        .last()
        .is_some_and(|e| day(e.time) > last.mjd + 1.0);
    if early || late {
        let _ = writeln!(
            messages,
            "{output}tides: the run is more than 1 day outside the dates of the ERP data"
        );
    }
}

/// The ocean loading values of the station of the marker `marker` in the BLQ file.
fn ocean_loading(
    path: &str,
    marker: &str,
    receiver: &str,
    output: &str,
    messages: &mut dyn Write,
) -> Option<OceanLoading> {
    if path.is_empty() {
        let _ = writeln!(
            messages,
            "{output}{receiver}: no ocean loading: file-blqfile is empty"
        );
        return None;
    }
    let found = File::open(path)
        .map_err(|error| error.to_string())
        .and_then(|file| {
            find_ocean_loading(BufReader::new(file), marker).map_err(|error| error.to_string())
        });
    match found {
        Ok(Some(loading)) => Some(loading),
        Ok(None) => {
            let _ = writeln!(
                messages,
                "{output}{receiver}: no ocean loading of the marker \"{}\" in {path}",
                marker.escape_debug()
            );
            None
        }
        Err(reason) => {
            let _ = writeln!(
                messages,
                "{output}{receiver}: {path}: BLQ file not readable: {reason}"
            );
            None
        }
    }
}
