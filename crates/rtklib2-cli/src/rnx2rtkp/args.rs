// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The arguments of the command `rnx2rtkp`: the help text and the options. No file
//! is opened here. The known differences have their text in the module
//! documentation of `rnx2rtkp/mod.rs`.

use rtklib2_core::time::Time;
use rtklib2_formats::options::{OptionSet, OptionValue};

use crate::options::{OptionError, number, read_time, real, value, values};

/// The date of `-ts` before any value is read (RTKLIB-EX value). A field that the
/// texts leave out keeps this value.
const START_DATE: [f64; 6] = [2000.0, 1.0, 1.0, 0.0, 0.0, 0.0];

/// The date of `-te` before any value is read (RTKLIB-EX value).
const END_DATE: [f64; 6] = [2000.0, 12.0, 31.0, 23.0, 59.0, 59.0];

/// The fields of a date that name a calendar minute: year, month, day, hour and
/// minute.
const MINUTE_FIELDS: usize = 5;

/// Index of the day in a date of six fields.
const DAY_FIELD: usize = 2;

/// The days that a month can end on, the longest first.
const LAST_DAYS: [f64; 4] = [31.0, 30.0, 29.0, 28.0];

/// The keys of the two options of `-bl`: the length and its deviation.
const BASELINE_KEYS: [&str; 2] = ["pos2-baselen", "pos2-basesig"];

/// The keys that hold the kind of the position of `-r` and `-l`: rover and base.
const POSITION_TYPE_KEYS: [&str; 2] = ["ant1-postype", "ant2-postype"];

/// The keys of the three values of a position: rover and base.
const POSITION_KEYS: [[&str; 2]; 3] = [
    ["ant1-pos1", "ant2-pos1"],
    ["ant1-pos2", "ant2-pos2"],
    ["ant1-pos3", "ant2-pos3"],
];

/// The options that set a key of the option file to their value.
const VALUE_OPTIONS: [(&str, &str); 4] = [
    ("-p", "pos1-posmode"),
    ("-m", "pos1-elmask"),
    ("-v", "pos2-arthres"),
    ("-d", "out-timendec"),
];

/// The options with no value: the key that they set and its word.
const FLAG_OPTIONS: [(&str, &str, &str); 10] = [
    ("-b", "pos1-soltype", "backward"),
    ("-c", "pos1-soltype", "combined"),
    ("-i", "pos2-armode", "instantaneous"),
    ("-h", "pos2-armode", "fix-and-hold"),
    ("-e", "out-solformat", "xyz"),
    ("-a", "out-solformat", "enu"),
    ("-n", "out-solformat", "nmea"),
    ("-g", "out-degform", "dms"),
    ("-t", "out-timeform", "hms"),
    ("-u", "out-timesys", "utc"),
];

/// The values of `pos1-navsys` that the letters of `-sys` add.
const SYSTEM_LETTERS: [(&str, i32); 6] = [
    ("G", 1),
    ("R", 4),
    ("E", 8),
    ("J", 16),
    ("C", 32),
    ("I", 64),
];

/// The systems of a set that names none: GPS, GLONASS, Galileo and BeiDou
/// (RTKLIB-EX value).
const DEFAULT_SYSTEMS: &str = "45";

/// The frequency counts that `-f` takes.
const FREQUENCIES: std::ops::RangeInclusive<u8> = 1..=4;

/// The keys that the command sets without `-k`: the mode is the kinematic one of
/// the option file, the base position is the mean of its single point solutions,
/// GLONASS ambiguities are fixed, the time is week and seconds and no system is
/// named, so that a run without `-sys` gets the default systems (RTKLIB-EX values).
const START_KEYS: [(&str, &str); 4] = [
    ("ant2-postype", "single"),
    ("pos2-gloarmode", "on"),
    ("out-timeform", "tow"),
    ("pos1-navsys", "0"),
];

/// Help text of the command.
pub(crate) const HELP_TEXT: &str = "
 usage: rtklib2 rnx2rtkp [option]... file file [...]

 Read RINEX observation and navigation files and compute the positions of the
 receiver (rover). The first observation file holds the rover observations. For
 the relative modes the second one holds the observations of the reference (base)
 station. At least one navigation file is needed.

 A file name may hold * in its last part (quote it for the shell). Input names
 and -o may hold %r, %b and the key words of time, such as %Y; those of time
 need -ts. Each rover of each base station is a run of its own.

 Options [default without -k]

     -?               print help (also --help, and -h as the only argument)
     -k file          read the options from an option file; other options on the
                      command line change what the file says [off]
     -o file          output file [standard output]
     -ts ds ts        start day and time (ds=y/m/d ts=h:m:s, GPST) [all]
     -te de te        end day and time (de=y/m/d te=h:m:s, GPST) [all]
     -ti tint         time interval (s), 0: each epoch [0]
     -p mode          mode: 0:single, 1:dgps, 2:kinematic, 3:static,
                      4:static-start, 5:movingbase, 6:fixed, 7:ppp-kine,
                      8:ppp-static, 9:ppp-fixed, as number or as word [2]
     -m mask          elevation mask (deg) [15]
     -sys s[,s...]    systems: G:GPS, R:GLONASS, E:Galileo, J:QZSS, C:BeiDou,
                      I:NavIC [G,R,E,C]
     -f freq          frequencies of the relative modes: 1:L1, 2:L1+L2,
                      3:L1+L2+L5, 4:L1+L2+L5+L6 [2]
     -v thres         threshold of the integer ambiguity check, 0: off [3.0]
     -b               backward solutions [off]
     -c               forward and backward solutions, combined [off]
     -i               instantaneous integer ambiguity resolution [off]
     -h               fix and hold integer ambiguity resolution [on]
     -bl len std      baseline length and its deviation (m) [off]
     -e               x/y/z ECEF positions [latitude/longitude/height]
     -a               e/n/u baseline [latitude/longitude/height]
     -n               NMEA-0183 sentences [off]
     -g               latitude and longitude as degrees, minutes, seconds [off]
     -t               time as yyyy/mm/dd hh:mm:ss.sss [week and seconds]
     -u               time in UTC [GPST]
     -d col           decimals of the time [3]
     -s sep           field separator [blank]
     -r x y z         reference position, ECEF (m), also the rover position of the
                      fixed modes [mean of the single point solutions]
     -l lat lon hgt   the same as latitude, longitude (deg) and height (m)
     --rover list     rover names for %r in file names, blanks between [none]
     --base list      base station names for %b, blanks between [none]
     -y level         solution status file, needs -o: 0:off, 1:states,
                      2:residuals [0]
     --version        print the version

 Some options and values are refused by this version; the program names them. The
 list is in guide/rnx2rtkp.md.
";

/// What the arguments ask for.
#[derive(Debug)]
pub(crate) enum Command {
    /// Print the help text.
    Help,
    /// Print the version.
    Version,
    /// Compute positions.
    Run(Box<Config>),
}

/// The arguments of a run.
#[derive(Debug, Default)]
pub(crate) struct Config {
    /// The option files of `-k`, in order.
    pub(crate) option_files: Vec<String>,
    /// The keys of the option file that the other options set, with their text, in
    /// order.
    pub(crate) changes: Vec<(&'static str, String)>,
    /// The field separator of `-s`, as typed.
    pub(crate) separator: Option<String>,
    /// The start of the time span of `-ts`, GPS time.
    pub(crate) start: Option<Time>,
    /// The end of the time span of `-te`, GPS time.
    pub(crate) end: Option<Time>,
    /// The time step of `-ti` (s); 0 for each epoch.
    pub(crate) interval: f64,
    /// The output file of `-o`; `None` for standard output.
    pub(crate) output: Option<String>,
    /// The rover names of `--rover`, which take the place of `%r`.
    pub(crate) rovers: Vec<String>,
    /// The base station names of `--base`, which take the place of `%b`.
    pub(crate) bases: Vec<String>,
    /// The input files, in order.
    pub(crate) inputs: Vec<String>,
}

/// The options of a run without `-k`, before any option of the command line.
pub(crate) fn start_set() -> Result<OptionSet, OptionError> {
    let mut set = OptionSet::default();
    for (key, text) in START_KEYS {
        set.set(key, text)
            .map_err(|error| OptionError(error.to_string()))?;
    }
    Ok(set)
}

impl Config {
    /// Adds the key and text that the option `name` with the value `typed` asks
    /// for. A set of start values judges the text, so that a bad value is found
    /// before a file is opened.
    fn change(
        &mut self,
        name: &str,
        key: &'static str,
        text: &str,
        typed: &str,
    ) -> Result<(), OptionError> {
        start_set()?.set(key, text).map_err(|error| {
            let reason = match error {
                rtklib2_formats::Error::OptionFile { key, reason } => {
                    format!("option {key}: {reason}")
                }
                other => other.to_string(),
            };
            OptionError(format!("value of {name} is not usable: {typed} ({reason})"))
        })?;
        self.changes.push((key, text.to_owned()));
        Ok(())
    }

    /// The options of the run. Without `-k` they are the start values, else the set
    /// of the last option file; `read` reads one file, and every file of `-k` is
    /// read. The other options then change the set in their order, wherever `-k`
    /// stands. A set that names no system gets GPS, GLONASS, Galileo and BeiDou.
    ///
    /// # Errors
    ///
    /// The first error of `read`.
    pub(crate) fn option_set(
        &self,
        mut read: impl FnMut(&str) -> Result<OptionSet, OptionError>,
    ) -> Result<OptionSet, OptionError> {
        let mut set = start_set()?;
        for path in &self.option_files {
            set = read(path)?;
        }
        let set_key = |set: &mut OptionSet, key, text| {
            set.set(key, text)
                .map_err(|error| OptionError(error.to_string()))
        };
        for (key, text) in &self.changes {
            set_key(&mut set, key, text)?;
        }
        if set.get("pos1-navsys") == Some(&OptionValue::Integer(0)) {
            set_key(&mut set, "pos1-navsys", DEFAULT_SYSTEMS)?;
        }
        Ok(set)
    }

    /// A solution status file has its name from the output file, so a status level
    /// above 0, from `-y` or from an option file, needs `-o`. `set` is the set of
    /// the run.
    ///
    /// # Errors
    ///
    /// The text of the error.
    pub(crate) fn check_status_output(&self, set: &OptionSet) -> Result<(), &'static str> {
        let wanted = matches!(
            set.get("out-outstat"),
            Some(OptionValue::Choice { number, .. }) if *number > 0
        );
        if wanted && self.output.is_none() {
            return Err("a status file needs an output file (-o)");
        }
        Ok(())
    }
}

/// The word of `out-outstat` for the level of `-y`: 0 or below is off, 1 the
/// states, 2 and above the residuals.
fn status_word(text: &str) -> Result<&'static str, OptionError> {
    match text.parse::<i64>() {
        Ok(..=0) => Ok("off"),
        Ok(1) => Ok("state"),
        Ok(_) => Ok("residual"),
        Err(_) => Err(OptionError(format!(
            "value of -y is not a whole number: {text}"
        ))),
    }
}

/// The time of `-ts` or `-te`. A date or a time of day that the calendar does not
/// have is an error, such as 31 April or the second 60.
fn span_time(
    name: &str,
    date_text: &str,
    time_text: &str,
    date: &mut [f64; 6],
) -> Result<Time, OptionError> {
    let time = read_time(name, date_text, time_text, date)?;
    if time.to_calendar().into_array()[..MINUTE_FIELDS] != date[..MINUTE_FIELDS] {
        return Err(OptionError(format!(
            "value of {name} is not a time: {date_text} {time_text}"
        )));
    }
    Ok(time)
}

/// The time of `-te`, as `span_time`. A date with no day is the last day of its
/// month.
fn end_time(date_text: &str, time_text: &str, date: &mut [f64; 6]) -> Result<Time, OptionError> {
    if date_text.split('/').count() > DAY_FIELD {
        return span_time("-te", date_text, time_text, date);
    }
    let [long @ .., shortest] = LAST_DAYS;
    for day in long {
        date[DAY_FIELD] = day;
        if let Ok(time) = span_time("-te", date_text, time_text, date) {
            return Ok(time);
        }
    }
    date[DAY_FIELD] = shortest;
    span_time("-te", date_text, time_text, date)
}

/// The value of `pos1-navsys` for the letters of `-sys`, split at commas.
fn systems(text: &str) -> Result<i32, OptionError> {
    text.split(',').try_fold(0, |sum, letter| {
        match SYSTEM_LETTERS.iter().find(|(known, _)| *known == letter) {
            Some((_, system)) => Ok(sum | system),
            None => Err(OptionError(format!(
                "value of -sys is not a list of systems (G,R,E,J,C,I): {text}"
            ))),
        }
    })
}

/// The names of a list of `--rover` or `--base`: blanks stand between them. A
/// name that is given twice is an error.
fn station_names(option: &str, text: &str) -> Result<Vec<String>, OptionError> {
    let names: Vec<String> = text
        .split(' ')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    let twice = names.iter().enumerate();
    match twice
        .filter(|(at, name)| names[..*at].contains(name))
        .map(|(_, name)| name)
        .next()
    {
        Some(name) => Err(OptionError(format!("name given twice in {option}: {name}"))),
        None => Ok(names),
    }
}

/// Reads the arguments after the command name, in order.
pub(crate) fn parse(args: &[String]) -> Result<Command, OptionError> {
    if args.len() == 1 && args[0] == "-h" {
        return Ok(Command::Help);
    }
    let mut config = Config::default();
    let (mut start_date, mut end_date) = (START_DATE, END_DATE);
    let mut index = 0;
    while index < args.len() {
        let name = args[index].as_str();
        if let Some((_, key, word)) = FLAG_OPTIONS.iter().find(|(flag, ..)| *flag == name) {
            config.change(name, key, word, word)?;
            index += 1;
            continue;
        }
        if let Some((_, key)) = VALUE_OPTIONS.iter().find(|(option, _)| *option == name) {
            let text = value(args, &mut index)?;
            config.change(name, key, text, text)?;
            index += 1;
            continue;
        }
        match name {
            "-ts" => {
                let [date_text, time_text] = values(args, &mut index)?;
                config.start = Some(span_time(name, date_text, time_text, &mut start_date)?);
            }
            "-te" => {
                let [date_text, time_text] = values(args, &mut index)?;
                config.end = Some(end_time(date_text, time_text, &mut end_date)?);
            }
            "-ti" => {
                let text = value(args, &mut index)?;
                config.interval = real(name, text)?;
                if config.interval < 0.0 {
                    return Err(OptionError(format!("value of -ti is below 0: {text}")));
                }
            }
            "-bl" => {
                let texts: [&str; 2] = values(args, &mut index)?;
                for (key, text) in BASELINE_KEYS.into_iter().zip(texts) {
                    config.change(name, key, text, text)?;
                }
            }
            "-r" | "-l" => {
                let texts: [&str; 3] = values(args, &mut index)?;
                let kind = if name == "-r" { "xyz" } else { "llh" };
                for key in POSITION_TYPE_KEYS {
                    config.change(name, key, kind, kind)?;
                }
                for (keys, text) in POSITION_KEYS.into_iter().zip(texts) {
                    for key in keys {
                        config.change(name, key, text, text)?;
                    }
                }
            }
            "-y" => {
                let text = value(args, &mut index)?;
                config.change(name, "out-outstat", status_word(text)?, text)?;
            }
            "-sys" => {
                let text = value(args, &mut index)?;
                let sum = systems(text)?.to_string();
                config.change(name, "pos1-navsys", &sum, text)?;
            }
            "-f" => {
                let text = value(args, &mut index)?;
                let count: u8 = number(name, text)?;
                if !FREQUENCIES.contains(&count) {
                    return Err(OptionError(format!("value of -f is out of range: {text}")));
                }
                // The key takes the number of the word of its list.
                config.change(name, "pos1-frequency", &count.to_string(), text)?;
            }
            "-s" => config.separator = Some(value(args, &mut index)?.to_owned()),
            "-?" | "--help" => return Ok(Command::Help),
            "--version" => return Ok(Command::Version),
            "-k" => config
                .option_files
                .push(value(args, &mut index)?.to_owned()),
            "-o" => {
                let text = value(args, &mut index)?;
                config.output = (!text.is_empty()).then(|| text.to_owned());
            }
            "--rover" => config.rovers = station_names(name, value(args, &mut index)?)?,
            "--base" => config.bases = station_names(name, value(args, &mut index)?)?,
            // A trace file is no part of this program.
            "-x" => {
                return Err(OptionError(format!("option not supported: {name}")));
            }
            _ if name.starts_with('-') => {
                return Err(OptionError(format!("unknown option: {name}")));
            }
            _ => config.inputs.push(name.to_owned()),
        }
        index += 1;
    }
    if let (Some(start), Some(end)) = (config.start, config.end)
        && end < start
    {
        return Err(OptionError(
            "the time of -te is before the time of -ts".to_owned(),
        ));
    }
    Ok(Command::Run(Box::new(config)))
}

#[cfg(test)]
mod tests;
