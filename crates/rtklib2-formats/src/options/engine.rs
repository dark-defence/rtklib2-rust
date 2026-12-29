// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The values of an option set as options of the positioning engines, and the values
//! that this library cannot do.

use super::value::MASK_LEVELS;
use super::{OptionSet, OptionValue};
use crate::antex::{AntennaFile, AntennaSetup, set_up_antenna};
use crate::rinex::ObsStation;
use rtklib2_core::coord::{EcefPosition, EnuVector, Geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::EphemerisSource;
use rtklib2_core::post::{Direction, PostOptions};
use rtklib2_core::rtk::{
    AmbiguityMode, BaselineConstraint, GlonassAmbiguity, RtkIonosphere, RtkMode, RtkOptions,
    RtkTroposphere,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SnrMask, SppIonosphere, SppOptions};
use std::fmt::{self, Write as _};

/// A value of an option set that this library cannot do. The methods that make the
/// options of an engine or of the position writer return a list of these: a program must
/// look at the list, because a run with the options alone does not do what the value
/// asks.
///
/// The list depends on the values, not on the lines of a file. A key that the file does
/// not have counts with its RTKLIB default. In the options, the field that such a key has
/// holds the default of the engine, not a near value.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedOption {
    /// The key.
    pub key: &'static str,
    /// Its value, as an option file holds it.
    pub value: String,
}

impl fmt::Display for UnsupportedOption {
    /// `key=value`. A character of the value that cannot be printed is escaped.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}=", self.key)?;
        for character in self.value.chars() {
            match character {
                // Kept as they are, so that a path stays readable.
                '\\' | '\'' | '"' => f.write_char(character)?,
                _ => write!(f, "{}", character.escape_debug())?,
            }
        }
        Ok(())
    }
}

/// The values of a key by its kind. A key of another kind gives an empty value; the
/// tests compare each field with a value of its own.
impl OptionSet {
    fn word(&self, key: &str) -> &str {
        match self.get(key) {
            Some(OptionValue::Choice { name, .. }) => name,
            _ => "",
        }
    }

    fn on(&self, key: &str) -> bool {
        self.word(key) == "on"
    }

    fn real(&self, key: &str) -> f64 {
        match self.get(key) {
            Some(OptionValue::Number(number)) => *number,
            _ => 0.0,
        }
    }

    fn whole(&self, key: &str) -> i32 {
        match self.get(key) {
            Some(OptionValue::Integer(number)) => *number,
            Some(OptionValue::Choice { number, .. }) => *number,
            _ => 0,
        }
    }

    fn text(&self, key: &str) -> &str {
        match self.get(key) {
            Some(OptionValue::Text(text)) => text,
            _ => "",
        }
    }
}

/// The systems in the order of a list of systems, each with its bit of `pos1-navsys`.
const NAVSYS_BITS: [(System, i32); 7] = [
    (System::Gps, 1),
    (System::Glonass, 4),
    (System::Galileo, 8),
    (System::Qzss, 16),
    (System::BeiDou, 32),
    (System::Navic, 64),
    (System::Sbas, 2),
];

impl OptionSet {
    fn systems(&self) -> Vec<System> {
        let mask = self.whole("pos1-navsys");
        NAVSYS_BITS
            .iter()
            .filter(|(_, bit)| mask & bit != 0)
            .map(|&(system, _)| system)
            .collect()
    }
}

/// The run that a list of unsupported values is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Run {
    /// The single point solution.
    Single,
    /// The RTK engine alone: the caller has its own loop over the epochs.
    Rtk,
    /// A relative run over whole files.
    Post,
}

/// What the library does with a key.
enum State {
    /// The value goes into a field of the options, into a position or into the choice
    /// of a header.
    Field,
    /// The value decides, by the rule of the key, whether the engine can do it.
    Judged(fn(&OptionSet, Run) -> bool),
    /// As `Judged`, for a key with no field: the way back from engine options gives it
    /// its default, which is what an engine does.
    NoField(fn(&OptionSet, Run) -> bool),
    /// The value goes into a field of the options, but a program that runs a whole file
    /// cannot do each value of the field: the first rule is for the options of an
    /// engine, the second for the list of a whole file.
    EngineField(fn(&OptionSet) -> bool, fn(&OptionSet) -> bool),
    /// A key of the solution file: the rule says whether the position writer cannot do
    /// the value. Listed by `pos_options` and by the list of a whole file.
    Output(fn(&OptionSet) -> bool),
    /// The value changes no result, for the given reason.
    NoEffect(#[allow(dead_code, reason = "states why; a test reads it")] &'static str),
}

const NOT_READ: &str = "RTKLIB-EX does not read it";
const REAL_TIME: &str = "for real time programs only";
const PPP: &str = "precise point positioning only: the mode is listed";
const TIDE_FILE: &str = "a file of the tides: the program that runs the data reads it";
const ANTENNA_FILE: &str = "the file of the antenna types: rtk_options_with_antennas takes it read";
const BEHIND: &str = "acts only with a value of another key that is listed";
const NO_SOLUTION: &str = "no effect on a solution";

fn relative_text(set: &OptionSet, run: Run, key: &str) -> bool {
    run != Run::Single && !set.text(key).is_empty()
}

fn relative_negative(set: &OptionSet, run: Run, key: &str) -> bool {
    run != Run::Single && set.whole(key) < 0
}

/// A geoid model that is not the built-in one, in a solution file that has geoid heights:
/// latitude and longitude with `out-height` `geodetic`, or NMEA sentences. RTKLIB-EX takes
/// the built-in model with no word when `file-geoidfile` is empty; the key is listed also
/// then.
fn geoid_model_not_built_in(set: &OptionSet) -> bool {
    set.word("out-geoid") != "internal"
        && match set.word("out-solformat") {
            "llh" => set.word("out-height") == "geodetic",
            "nmea" => true,
            _ => false,
        }
}

/// A latitude or a longitude (degrees) out of range, of a position in the `llh` form.
fn bad_angle(set: &OptionSet, run: Run, type_key: &str, key: &str, latitude: bool) -> bool {
    let angle = set.real(key).to_radians();
    let checked = if latitude {
        Geodetic::try_new(angle, 0.0, 0.0)
    } else {
        Geodetic::try_new(0.0, angle, 0.0)
    };
    run != Run::Single && set.word(type_key) == "llh" && checked.is_err()
}

fn position_mode(set: &OptionSet, run: Run) -> bool {
    let supported = ["kinematic", "dgps", "static", "static-start", "fixed"];
    run != Run::Single && !supported.contains(&set.word("pos1-posmode"))
}

fn solution_type(set: &OptionSet, run: Run) -> bool {
    // A run over whole files does each word.
    run == Run::Rtk && set.word("pos1-soltype") != "forward"
}

/// The source of the base position. A run over whole files finds it in the data for
/// each word but `rtcm`; the engine alone needs a position, so `llh` or `xyz`.
fn base_position_type(set: &OptionSet, run: Run) -> bool {
    let word = set.word("ant2-postype");
    match run {
        Run::Single => false,
        Run::Rtk => !["llh", "xyz"].contains(&word),
        Run::Post => word == "rtcm",
    }
}

/// The source of the known rover position, read in the mode `fixed` only. A run over
/// whole files finds it in the data for each word but `rtcm`; the engine alone needs a
/// position, so `llh` or `xyz`.
fn rover_position_type(set: &OptionSet, run: Run) -> bool {
    let word = set.word("ant1-postype");
    set.word("pos1-posmode") == "fixed"
        && match run {
            Run::Single => false,
            Run::Rtk => !["llh", "xyz"].contains(&word),
            Run::Post => word == "rtcm",
        }
}

use State::{EngineField, Field, Judged, NoEffect, NoField, Output};

/// Every key of an option file with its state, in the order of the file.
#[rustfmt::skip]
const STATES: [(&str, State); 128] = [
    ("pos1-posmode", Judged(position_mode)),
    ("pos1-frequency", Field),
    ("pos1-soltype", NoField(solution_type)),
    ("pos1-elmask", Field),
    ("pos1-snrmask_r", Field),
    ("pos1-snrmask_b", Field),
    ("pos1-snrmask_L1", Field),
    ("pos1-snrmask_L2", Field),
    ("pos1-snrmask_L5", Field),
    ("pos1-snrmask_L6", Field),
    ("pos1-dynamics", Field),
    ("pos1-tidecorr", Field),
    ("pos1-ionoopt", Judged(|s, r| r == Run::Single && !["brdc", "qzs-brdc"].contains(&s.word("pos1-ionoopt")))),
    ("pos1-tropopt", Judged(|s, r| r == Run::Single && ["off", "sbas"].contains(&s.word("pos1-tropopt")))),
    // The engines take precise products and corrections; the programs open neither, so a
    // run of a whole file would have no solution.
    ("pos1-sateph", EngineField(|s| !["brdc", "precise", "brdc+ssrapc", "brdc+ssrcom"].contains(&s.word("pos1-sateph")), |s| s.word("pos1-sateph") != "brdc")),
    ("pos1-posopt1", NoEffect(PPP)),
    ("pos1-posopt2", Field),
    ("pos1-posopt3", NoEffect(PPP)),
    ("pos1-posopt4", NoEffect(PPP)),
    ("pos1-posopt5", Field),
    ("pos1-posopt6", NoEffect(PPP)),
    ("pos1-exclsats", Field),
    ("pos1-navsys", Field),
    ("pos2-armode", Field),
    ("pos2-gloarmode", Field),
    ("pos2-bdsarmode", Field),
    ("pos2-arfilter", Field),
    ("pos2-arthres", Field),
    ("pos2-arthresmin", Field),
    ("pos2-arthresmax", Field),
    ("pos2-arthres1", Field),
    ("pos2-arthres2", Field),
    ("pos2-arthres3", Field),
    ("pos2-arthres4", Field),
    ("pos2-varholdamb", Field),
    ("pos2-gainholdamb", Field),
    ("pos2-arlockcnt", Field),
    ("pos2-minfixsats", Judged(|s, r| relative_negative(s, r, "pos2-minfixsats"))),
    ("pos2-minholdsats", Judged(|s, r| relative_negative(s, r, "pos2-minholdsats"))),
    ("pos2-mindropsats", Judged(|s, r| relative_negative(s, r, "pos2-mindropsats"))),
    ("pos2-arelmask", Field),
    ("pos2-arminfix", Judged(|s, r| relative_negative(s, r, "pos2-arminfix"))),
    ("pos2-armaxiter", NoEffect(NOT_READ)),
    ("pos2-elmaskhold", Field),
    ("pos2-aroutcnt", Judged(|s, r| relative_negative(s, r, "pos2-aroutcnt"))),
    ("pos2-maxage", Field),
    ("pos2-syncsol", NoEffect(NOT_READ)),
    ("pos2-slipthres", Field),
    ("pos2-dopthres", Field),
    ("pos2-rejionno", Field),
    ("pos2-rejphase", Field),
    ("pos2-rejcode", Field),
    ("pos2-niter", Judged(|s, r| relative_negative(s, r, "pos2-niter"))),
    ("pos2-baselen", Field),
    ("pos2-basesig", Field),
    ("out-solformat", Field),
    ("out-outhead", Field),
    ("out-outopt", Field),
    ("out-outvel", Field),
    ("out-timesys", Field),
    ("out-timeform", Field),
    ("out-timendec", Field),
    ("out-degform", Field),
    ("out-fieldsep", Field),
    ("out-outsingle", Field),
    ("out-maxsolstd", Field),
    ("out-height", Field),
    ("out-geoid", Output(geoid_model_not_built_in)),
    ("out-solstatic", Field),
    ("out-nmeaintv1", Field),
    ("out-nmeaintv2", Field),
    ("out-outstat", NoEffect(NO_SOLUTION)),
    ("stats-eratio1", Field),
    ("stats-eratio2", Field),
    ("stats-eratio5", Field),
    ("stats-eratio6", Field),
    ("stats-errphase", Field),
    ("stats-errphaseel", Field),
    ("stats-errphasebl", Field),
    ("stats-errdoppler", Field),
    ("stats-snrmax", Field),
    ("stats-errsnr", Field),
    ("stats-errrcv", Field),
    ("stats-stdbias", Field),
    ("stats-stdiono", Field),
    ("stats-stdtrop", Field),
    ("stats-prnaccelh", Field),
    ("stats-prnaccelv", Field),
    ("stats-prnbias", Field),
    ("stats-prniono", Field),
    ("stats-prntrop", Field),
    ("stats-prnpos", NoEffect(PPP)),
    ("stats-clkstab", Field),
    ("ant1-postype", Judged(rover_position_type)),
    ("ant1-pos1", Judged(|s, r| bad_angle(s, r, "ant1-postype", "ant1-pos1", true))),
    ("ant1-pos2", Judged(|s, r| bad_angle(s, r, "ant1-postype", "ant1-pos2", false))),
    ("ant1-pos3", Field),
    ("ant1-anttype", NoField(|s, r| relative_text(s, r, "ant1-anttype"))),
    ("ant1-antdele", Field),
    ("ant1-antdeln", Field),
    ("ant1-antdelu", Field),
    ("ant2-postype", Judged(base_position_type)),
    ("ant2-pos1", Judged(|s, r| bad_angle(s, r, "ant2-postype", "ant2-pos1", true))),
    ("ant2-pos2", Judged(|s, r| bad_angle(s, r, "ant2-postype", "ant2-pos2", false))),
    ("ant2-pos3", Field),
    ("ant2-anttype", NoField(|s, r| relative_text(s, r, "ant2-anttype"))),
    ("ant2-antdele", Field),
    ("ant2-antdeln", Field),
    ("ant2-antdelu", Field),
    ("ant2-maxaveep", NoEffect(REAL_TIME)),
    ("ant2-initrst", NoEffect(REAL_TIME)),
    ("misc-timeinterp", Field),
    ("misc-sbasatsel", NoEffect(BEHIND)),
    ("misc-rnxopt1", NoField(|s, _| !s.text("misc-rnxopt1").is_empty())),
    ("misc-rnxopt2", NoField(|s, _| !s.text("misc-rnxopt2").is_empty())),
    ("misc-pppopt", NoEffect(PPP)),
    ("file-satantfile", NoEffect(BEHIND)),
    ("file-rcvantfile", NoEffect(ANTENNA_FILE)),
    ("file-staposfile", Field),
    ("file-geoidfile", NoEffect(BEHIND)),
    ("file-ionofile", NoEffect(BEHIND)),
    ("file-dcbfile", NoField(|s, _| !s.text("file-dcbfile").is_empty())),
    ("file-eopfile", NoEffect(TIDE_FILE)),
    ("file-blqfile", NoEffect(TIDE_FILE)),
    ("file-tempdir", NoEffect(NO_SOLUTION)),
    ("file-geexefile", NoEffect(NO_SOLUTION)),
    ("file-solstatfile", NoEffect(REAL_TIME)),
    ("file-tracefile", NoEffect(NO_SOLUTION)),
];

impl OptionSet {
    /// The values that a run cannot do, in the order of the file; with `output` also
    /// those of the solution file, and those that only a run of a whole file cannot do.
    fn listed(&self, run: Run, output: bool) -> Vec<UnsupportedOption> {
        self.values_where(|state| match state {
            Judged(rule) | NoField(rule) => rule(self, run),
            Output(rule) => output && rule(self),
            EngineField(engine, file) => {
                if output {
                    file(self)
                } else {
                    engine(self)
                }
            }
            Field | NoEffect(_) => false,
        })
    }

    /// The values of the keys whose state `listed` takes, in the order of the file.
    fn values_where(&self, listed: impl Fn(&State) -> bool) -> Vec<UnsupportedOption> {
        STATES
            .iter()
            .filter(|(_, state)| listed(state))
            .filter_map(|&(key, _)| {
                let value = self.get(key)?.to_string();
                Some(UnsupportedOption { key, value })
            })
            .collect()
    }
}

/// The keys of the mask levels, by frequency index.
const MASK_KEYS: [&str; 4] = [
    "pos1-snrmask_L1",
    "pos1-snrmask_L2",
    "pos1-snrmask_L5",
    "pos1-snrmask_L6",
];

impl OptionSet {
    fn snr_mask(&self) -> SnrMask {
        let mut levels = [[0.0; MASK_LEVELS]; MASK_KEYS.len()];
        for (row, key) in levels.iter_mut().zip(MASK_KEYS) {
            // The set holds a mask as nine finite numbers with commas.
            for (level, field) in row.iter_mut().zip(self.text(key).split(',')) {
                *level = field.parse().unwrap_or_default();
            }
        }
        SnrMask::try_new(levels).unwrap_or_default()
    }

    /// The excluded and the included satellites of `pos1-exclsats`.
    fn satellite_lists(&self) -> (Vec<Satellite>, Vec<Satellite>) {
        let (mut excluded, mut included) = (Vec::new(), Vec::new());
        for word in self.text("pos1-exclsats").split_whitespace() {
            let (list, id) = match word.strip_prefix('+') {
                Some(id) => (&mut included, id),
                None => (&mut excluded, word),
            };
            list.extend(id.parse::<Satellite>().ok());
        }
        (excluded, included)
    }

    /// Options of the single point solution, and the values that it cannot do.
    ///
    /// The values are read as if `pos1-posmode` were `single`; that key is not looked
    /// at. An angle of the file is in degrees, the options hold radians. A key in the
    /// list leaves its field, if it has one, at the default of the engine. `pos1-navsys`
    /// 0 gives an empty list of systems, and a run then has no solution.
    ///
    /// `pos1-sateph` `precise` gives [`EphemerisSource::Precise`]: the caller then puts
    /// the products into the navigation data ([`Navigation::set_precise`]). `brdc+ssrapc`
    /// gives [`EphemerisSource::CorrectedAntenna`] and `brdc+ssrcom`
    /// [`EphemerisSource::CorrectedMass`]: the caller then puts the corrections there
    /// ([`Navigation::corrections_mut`]).
    ///
    /// [`Navigation::set_precise`]: rtklib2_core::ephemeris::Navigation::set_precise
    /// [`Navigation::corrections_mut`]: rtklib2_core::ephemeris::Navigation::corrections_mut
    pub fn spp_options(&self) -> (SppOptions, Vec<UnsupportedOption>) {
        let mut options = SppOptions::default();
        options.elevation_mask = self.real("pos1-elmask").to_radians();
        options.systems = self.systems();
        options.ionosphere = match self.word("pos1-ionoopt") {
            "qzs-brdc" => SppIonosphere::BroadcastQzss,
            _ => SppIonosphere::Broadcast,
        };
        options.raim = self.on("pos1-posopt5");
        options.ephemeris = self.ephemeris();
        options.phase_error = self.real("stats-errphase");
        options.phase_error_elevation = self.real("stats-errphaseel");
        options.error_ratio = self.real("stats-eratio1");
        options.snr_max = self.real("stats-snrmax");
        options.snr_error = self.real("stats-errsnr");
        options.receiver_error = self.real("stats-errrcv");
        options.doppler_error = self.real("stats-errdoppler");
        options.snr_mask = self.on("pos1-snrmask_r").then(|| self.snr_mask());
        (options.excluded_satellites, options.included_satellites) = self.satellite_lists();
        (options, self.listed(Run::Single, false))
    }
}

impl OptionSet {
    /// The field of `pos1-sateph`; a word with no variant gives the default.
    fn ephemeris(&self) -> EphemerisSource {
        match self.word("pos1-sateph") {
            "precise" => EphemerisSource::Precise,
            "brdc+ssrapc" => EphemerisSource::CorrectedAntenna,
            "brdc+ssrcom" => EphemerisSource::CorrectedMass,
            _ => EphemerisSource::Broadcast,
        }
    }
}

/// The bits of `pos1-tidecorr`: solid earth tide, ocean loading and pole tide.
const TIDE_SOLID: i32 = 1;
const TIDE_OCEAN: i32 = 2;
const TIDE_POLE: i32 = 4;

/// A whole number for a field without sign; a negative one gives the default.
fn count(number: i32, default: u32) -> u32 {
    u32::try_from(number).unwrap_or(default)
}

impl OptionSet {
    /// Options of the RTK engine, and the values that it cannot do.
    ///
    /// An angle of the file is in degrees, the options hold radians. A key in the list
    /// leaves its field, if it has one, at the default of the engine. The engine runs
    /// forward, so each other `pos1-soltype` is in the list, and it takes no position of
    /// the base from data, so each `ant2-postype` but `llh` and `xyz` is in the list too
    /// (in the mode `fixed` the same holds for `ant1-postype`); see
    /// [`OptionSet::post_options`] for a run over whole files. A value that the engine
    /// refuses, as `pos2-niter` 0, is passed on: [`Rtk::new`] gives the error.
    /// `pos1-navsys` 0 gives an empty list of systems, and a run then has no solution.
    /// `pos1-sateph` is taken as by [`OptionSet::spp_options`].
    ///
    /// `pos1-tidecorr` sets the flags of [`RtkOptions::tides`]. No file is read here: the
    /// caller adds the Earth orientation records (`file-eopfile`) and the ocean loading
    /// values of rover and base (`file-blqfile`), as it adds precise products.
    ///
    /// [`Rtk::new`]: rtklib2_core::rtk::Rtk::new
    pub fn rtk_options(&self) -> (RtkOptions, Vec<UnsupportedOption>) {
        (self.engine_options(), self.listed(Run::Rtk, false))
    }

    /// [`OptionSet::rtk_options`] with both antennas set up: the types of `ant1-anttype`
    /// and `ant2-anttype` are looked for in `file`, which is the file of
    /// `file-rcvantfile` as [`read_antenna_file`] gives it ([`AntennaFile::default`]
    /// with no file). The type `*` takes the type and the delta of the observation
    /// header `rover` or `base` ([`set_up_antenna`]).
    ///
    /// The set-ups, rover then base, say what was found: an antenna with
    /// `matched` `None` has its delta only. The list does not name the two types.
    ///
    /// [`read_antenna_file`]: crate::antex::read_antenna_file
    pub fn rtk_options_with_antennas(
        &self,
        rover: &ObsStation,
        base: &ObsStation,
        file: &AntennaFile,
    ) -> (RtkOptions, [AntennaSetup; 2], Vec<UnsupportedOption>) {
        let (mut options, mut unsupported) = self.rtk_options();
        let setups = [(&ROVER_ANTENNA, rover), (&BASE_ANTENNA, base)].map(|(keys, station)| {
            let name = self.text(keys.name);
            set_up_antenna(name, self.antenna_delta(keys), station, file)
        });
        [options.antenna_rover, options.antenna_base] =
            [&setups[0], &setups[1]].map(|setup| setup.antenna.clone());
        unsupported.retain(|value| ![ROVER_ANTENNA.name, BASE_ANTENNA.name].contains(&value.key));
        (options, setups, unsupported)
    }

    fn antenna_delta(&self, keys: &AntennaKeys) -> EnuVector {
        EnuVector::from_raw(keys.delta.map(|key| self.real(key)))
    }

    fn engine_options(&self) -> RtkOptions {
        let mut options = RtkOptions::default();
        options.mode = match self.word("pos1-posmode") {
            "dgps" => RtkMode::Dgps,
            "static" => RtkMode::Static,
            "static-start" => RtkMode::StaticStart,
            "fixed" => RtkMode::Fixed,
            _ => RtkMode::Kinematic,
        };
        // The other modes do not read the key; see `OptionSet::rover_position` for its forms.
        if options.mode == RtkMode::Fixed {
            options.rover_position = self.rover_position();
        }
        // The number of the word is the number of frequencies.
        options.frequencies = count(self.whole("pos1-frequency"), 0) as usize;
        options.systems = self.systems();
        options.elevation_mask = self.real("pos1-elmask").to_radians();
        options.dynamics = self.on("pos1-dynamics");
        options.ionosphere = match self.word("pos1-ionoopt") {
            "dual-freq" => RtkIonosphere::IonoFree,
            "est-stec" => RtkIonosphere::Estimate,
            _ => RtkIonosphere::Off,
        };
        options.troposphere = match self.word("pos1-tropopt") {
            "est-ztd" => RtkTroposphere::Estimate,
            "est-ztdgrad" => RtkTroposphere::EstimateGradient,
            _ => RtkTroposphere::Model,
        };
        options.raim = self.on("pos1-posopt5");
        options.ephemeris = self.ephemeris();
        options.antenna_variation = self.on("pos1-posopt2");
        // Other bits have no tide.
        let tides = self.whole("pos1-tidecorr");
        options.tides.solid = tides & TIDE_SOLID != 0;
        options.tides.ocean = tides & TIDE_OCEAN != 0;
        options.tides.pole = tides & TIDE_POLE != 0;
        options.antenna_rover.delta = self.antenna_delta(&ROVER_ANTENNA);
        options.antenna_base.delta = self.antenna_delta(&BASE_ANTENNA);
        options.max_outage = count(self.whole("pos2-aroutcnt"), options.max_outage);
        options.min_lock = self.whole("pos2-arlockcnt");
        options.max_age = self.real("pos2-maxage");
        options.slip_threshold_gf = Some(self.real("pos2-slipthres"));
        options.slip_threshold_doppler = Some(self.real("pos2-dopthres")).filter(|&v| v > 0.0);
        options.max_innovation_phase = self.real("pos2-rejphase");
        options.max_innovation_code = self.real("pos2-rejcode");
        options.iterations = count(self.whole("pos2-niter"), options.iterations);
        options.output_single = self.on("out-outsingle");
        options.interpolate_base = self.on("misc-timeinterp");
        let length = self.real("pos2-baselen");
        options.baseline =
            (length > 0.0).then(|| BaselineConstraint::new(length, self.real("pos2-basesig")));
        options.error_ratio = [
            "stats-eratio1",
            "stats-eratio2",
            "stats-eratio5",
            "stats-eratio6",
        ]
        .map(|key| self.real(key));
        options.phase_error = self.real("stats-errphase");
        options.phase_error_elevation = self.real("stats-errphaseel");
        options.phase_error_baseline = self.real("stats-errphasebl");
        options.snr_max = self.real("stats-snrmax");
        options.snr_error = self.real("stats-errsnr");
        options.snr_mask = self.snr_mask();
        options.snr_mask_rover = self.on("pos1-snrmask_r");
        options.snr_mask_base = self.on("pos1-snrmask_b");
        (options.excluded_satellites, options.included_satellites) = self.satellite_lists();
        options.receiver_error = self.real("stats-errrcv");
        options.doppler_error = self.real("stats-errdoppler");
        options.clock_stability = self.real("stats-clkstab");
        options.bias_std = self.real("stats-stdbias");
        options.ionosphere_std = self.real("stats-stdiono");
        options.troposphere_std = self.real("stats-stdtrop");
        options.bias_noise = self.real("stats-prnbias");
        options.ionosphere_noise = self.real("stats-prniono");
        options.troposphere_noise = self.real("stats-prntrop");
        options.acceleration_noise_horizontal = self.real("stats-prnaccelh");
        options.acceleration_noise_vertical = self.real("stats-prnaccelv");
        options.position_variance_limit = self.real("pos2-arthres1");
        self.set_ambiguity(&mut options);
        options
    }

    fn set_ambiguity(&self, options: &mut RtkOptions) {
        let ambiguity = &mut options.ambiguity;
        ambiguity.mode = match self.word("pos2-armode") {
            "continuous" => AmbiguityMode::Continuous,
            "instantaneous" => AmbiguityMode::Instantaneous,
            "fix-and-hold" => AmbiguityMode::FixAndHold,
            _ => AmbiguityMode::Off,
        };
        ambiguity.glonass = match self.word("pos2-gloarmode") {
            "off" => GlonassAmbiguity::Off,
            "autocal" => GlonassAmbiguity::AutoCalibration,
            "fix-and-hold" => GlonassAmbiguity::FixAndHold,
            _ => GlonassAmbiguity::On,
        };
        ambiguity.beidou = self.on("pos2-bdsarmode");
        ambiguity.filter_new_satellites = self.on("pos2-arfilter");
        ambiguity.ratio_threshold = self.real("pos2-arthres");
        ambiguity.ratio_threshold_min = self.real("pos2-arthresmin");
        ambiguity.ratio_threshold_max = self.real("pos2-arthresmax");
        ambiguity.elevation_mask = self.real("pos2-arelmask").to_radians();
        let fixed = self.whole("pos2-minfixsats");
        ambiguity.min_fixed_satellites = count(fixed, ambiguity.min_fixed_satellites);
        let dropped = self.whole("pos2-mindropsats");
        ambiguity.min_drop_pairs = count(dropped, ambiguity.min_drop_pairs);
        let epochs = self.whole("pos2-arminfix");
        ambiguity.min_fixed_epochs = count(epochs, ambiguity.min_fixed_epochs);
        ambiguity.hold_variance = self.real("pos2-varholdamb");
        ambiguity.hold_gain = self.real("pos2-gainholdamb");
        let pairs = self.whole("pos2-minholdsats");
        ambiguity.min_hold_pairs = count(pairs, ambiguity.min_hold_pairs);
        ambiguity.hold_elevation_mask = self.real("pos2-elmaskhold").to_radians();
        ambiguity.glonass_bias = self.real("pos2-arthres2");
        ambiguity.glonass_bias_variance = self.real("pos2-arthres3");
        ambiguity.glonass_bias_noise = self.real("pos2-arthres4");
    }
}

/// The keys of one antenna: the type and the delta to the east, north and up.
struct AntennaKeys {
    name: &'static str,
    delta: [&'static str; 3],
}

const ROVER_ANTENNA: AntennaKeys = AntennaKeys {
    name: "ant1-anttype",
    delta: ["ant1-antdele", "ant1-antdeln", "ant1-antdelu"],
};

const BASE_ANTENNA: AntennaKeys = AntennaKeys {
    name: "ant2-anttype",
    delta: ["ant2-antdele", "ant2-antdeln", "ant2-antdelu"],
};

/// The keys of the position of one antenna: the form and the three numbers.
struct PositionKeys {
    form: &'static str,
    numbers: [&'static str; 3],
}

const ROVER: PositionKeys = PositionKeys {
    form: "ant1-postype",
    numbers: ["ant1-pos1", "ant1-pos2", "ant1-pos3"],
};

const BASE: PositionKeys = PositionKeys {
    form: "ant2-postype",
    numbers: ["ant2-pos1", "ant2-pos2", "ant2-pos3"],
};

impl OptionSet {
    /// The ECEF position of the rover antenna (m) from `ant1-postype` and `ant1-pos1`
    /// to `ant1-pos3`; see [`OptionSet::base_position`]. The engine options take it for the
    /// mode `fixed` only.
    pub fn rover_position(&self) -> Option<EcefPosition> {
        self.position(&ROVER)
    }

    /// The ECEF position of the base antenna (m) from `ant2-postype` and `ant2-pos1` to
    /// `ant2-pos3`: `llh` (latitude and longitude in degrees, height in m, on WGS84) or
    /// `xyz` (m).
    ///
    /// `None` when the three numbers are 0, when the form is another one (the position
    /// then comes from data that this set does not hold), and for a latitude or a
    /// longitude out of range. For `single`, `posfile` and `rinexhead` a run over files
    /// (`post_files` of the crate `rtklib2-stream`) finds the position.
    pub fn base_position(&self) -> Option<EcefPosition> {
        self.position(&BASE)
    }

    fn position(&self, keys: &PositionKeys) -> Option<EcefPosition> {
        let [first, second, third] = keys.numbers.map(|key| self.real(key));
        if [first, second, third] == [0.0; 3] {
            return None;
        }
        match self.word(keys.form) {
            "llh" => Geodetic::try_new(first.to_radians(), second.to_radians(), third)
                .ok()
                .map(|position| geodetic_to_ecef(&position)),
            "xyz" => EcefPosition::try_new(first, second, third).ok(),
            _ => None,
        }
    }
}

impl OptionSet {
    /// Options of a run over whole files, for [`rtklib2_core::post::process`]: the engine
    /// of `pos1-posmode` with its options, and the direction of `pos1-soltype`. With them
    /// come the values that such a run cannot do.
    ///
    /// With `pos1-posmode` `single` the options are those of
    /// [`OptionSet::spp_options`] and the run is forward; `pos1-soltype` and
    /// `out-solstatic` then change nothing. In each other case the options are those of
    /// [`OptionSet::rtk_options`], and `forward`, `backward`, `combined` and
    /// `combined-nophasereset` of `pos1-soltype` give [`Direction::Forward`],
    /// [`Direction::Backward`], [`Direction::Combined`] and
    /// [`Direction::CombinedKeepFilter`]. The tides of `pos1-tidecorr` have flags only, as
    /// [`OptionSet::rtk_options`] says. `out-solstatic` `single` gives
    /// [`PostOptions::one_solution`], which a run takes note of in a static mode only. With
    /// the `ant2-postype` `single`, `posfile` or `rinexhead`, [`OptionSet::base_position`]
    /// gives `None`: the run over files (`post_files` of the crate `rtklib2-stream`) finds
    /// the position. The same holds for `ant1-postype` and [`OptionSet::rover_position`] in
    /// the mode `fixed`.
    pub fn post_options(&self) -> (PostOptions, Vec<UnsupportedOption>) {
        if self.word("pos1-posmode") == "single" {
            let (options, unsupported) = self.spp_options();
            return (PostOptions::single(options), unsupported);
        }
        let mut options = PostOptions::relative(self.engine_options());
        options.direction = match self.word("pos1-soltype") {
            "backward" => Direction::Backward,
            "combined" => Direction::Combined,
            "combined-nophasereset" => Direction::CombinedKeepFilter,
            _ => Direction::Forward,
        };
        options.one_solution = self.word("out-solstatic") == "single";
        (options, self.listed(Run::Post, false))
    }

    /// All values that a run in the mode of the set cannot do: the lists of
    /// [`OptionSet::post_options`] and [`OptionSet::pos_options`], in the order of an
    /// option file. `pos1-sateph` `precise`, `brdc+ssrapc` and `brdc+ssrcom` are in this
    /// list and not in the lists of the engines: an engine takes precise products and
    /// corrections from the caller, but no option of a file names them.
    ///
    /// The list does not name `out-outstat`: no method takes it into options. A program
    /// that wants a status file reads the key with [`OptionSet::get`] and writes the
    /// file with [`StatusWriter`](crate::status::StatusWriter).
    ///
    /// Nor does it name `out-outopt`: [`OptionSet::pos_options`] leaves the option lines
    /// out. When [`OptionSet::writes_option_lines`] is true, put
    /// [`OptionSet::option_lines`] into
    /// [`PosOptions::option_lines`](crate::pos::PosOptions::option_lines).
    pub fn unsupported(&self) -> Vec<UnsupportedOption> {
        let run = match self.word("pos1-posmode") {
            "single" => Run::Single,
            _ => Run::Post,
        };
        self.listed(run, true)
    }
}

mod back;
mod lines;
mod output;

#[cfg(test)]
mod tests;
