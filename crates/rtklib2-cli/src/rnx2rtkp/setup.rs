// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! From an option set to the values that the run over files takes.

use std::path::Path;

use rtklib2_formats::options::{OptionSet, OptionValue};
use rtklib2_stream::post_files::{BasePosition, PostOutput};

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
/// A relative run with a position of `llh` or `xyz` that gives none, or with `posfile`
/// and no station file.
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

/// The form of the `.pos` file and its header. `separator` is that of `-s`, which
/// stands over that of the option file.
pub(super) fn output(set: &OptionSet, separator: Option<&str>) -> PostOutput {
    let mut output = PostOutput::default();
    output.pos = set.pos_options().0;
    if let Some(separator) = separator {
        output.pos.separator = separator.to_owned();
    }
    output.program = version_text();
    output.header = set.writes_header();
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
