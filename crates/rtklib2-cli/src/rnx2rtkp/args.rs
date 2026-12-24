// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The arguments of the command `rnx2rtkp`: the help text and the options. No file
//! is opened here. The known differences have their text in the module
//! documentation of `rnx2rtkp/mod.rs`.

use crate::options::{OptionError, value};

/// Help text of the command.
pub(crate) const HELP_TEXT: &str = "
 usage: rtklib2 rnx2rtkp [option]... file file [...]

 Read RINEX observation and navigation files and compute the positions of the
 receiver (rover). The first observation file holds the rover observations. For
 the relative modes the second one holds the observations of the reference (base)
 station. At least one navigation file is needed.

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
     -y level         solution status file, needs -o: 0:off, 1:states,
                      2:residuals [0]
     --version        print the version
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
    /// The output file of `-o`; `None` for standard output.
    pub(crate) output: Option<String>,
    /// The input files, in order.
    pub(crate) inputs: Vec<String>,
}

/// Reads the arguments after the command name, in order.
pub(crate) fn parse(args: &[String]) -> Result<Command, OptionError> {
    if args.len() == 1 && args[0] == "-h" {
        return Ok(Command::Help);
    }
    let mut config = Config::default();
    let mut index = 0;
    while index < args.len() {
        let name = args[index].as_str();
        match name {
            "-?" | "--help" => return Ok(Command::Help),
            "--version" => return Ok(Command::Version),
            "-k" => config
                .option_files
                .push(value(args, &mut index)?.to_owned()),
            "-o" => {
                let text = value(args, &mut index)?;
                config.output = (!text.is_empty()).then(|| text.to_owned());
            }
            // A trace file is no part of this program.
            "-x" | "--rover" | "--base" => {
                return Err(OptionError(format!("option not supported: {name}")));
            }
            _ if name.starts_with('-') => {
                return Err(OptionError(format!("unknown option: {name}")));
            }
            _ => config.inputs.push(name.to_owned()),
        }
        index += 1;
    }
    Ok(Command::Run(Box::new(config)))
}

#[cfg(test)]
mod tests;
