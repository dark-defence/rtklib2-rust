//! The one reader of a stored PPP run of the C program (`testdata/reference/commands.txt`,
//! section 76): the option file, the input files, the engine over the epochs and the status
//! file.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use crate::common::{SNR_MASK_KEYS, read_reference_text, snr_mask_row, testdata};
use rtklib2_core::Error;
use rtklib2_core::coord::{EcefPosition, EnuVector};
use rtklib2_core::earth::EarthOrientationTable;
use rtklib2_core::ephemeris::{EphemerisSource, Navigation};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::ppp::{
    Ppp, PppEvent, PppIonosphere, PppMode, PppOptions, PppStates, PppTroposphere,
};
use rtklib2_core::precise::PreciseProducts;
use rtklib2_core::rtk::SatelliteStatus;
use rtklib2_core::sat::System;
use rtklib2_core::spp::{SnrMask, Solution};
use rtklib2_core::time::Time;
use rtklib2_formats::antex::{read_antenna_file, set_up_antenna};
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::erp::read_erp;
use rtklib2_formats::rinex::{read_clock, read_nav_file, read_obs_file};
use rtklib2_formats::sp3::read_sp3;

/// The stored runs.
pub const PPP_RUNS: [&str; 10] = [
    "str_static",
    "str_grad",
    "str_fixed",
    "str_saas",
    "str_mops",
    "str_snr",
    "wut_dyn",
    "wut_back",
    "made_slip",
    "made_jump",
];

/// The stored runs with precise orbits and clocks. The runs `rapid_*` take the real
/// products of the STR1 day, the others made-up products. The run of Galileo alone
/// (`prec_gal`) is not here: RTKLIB-EX starts its clock at the clock of GPS, which without
/// GPS is 0 up to rounding, so its result follows the last digits.
pub const PRECISE_RUNS: [&str; 19] = [
    "prec_base",
    "prec_satant",
    "prec_rcvant",
    "prec_windup",
    "prec_ant",
    "prec_kine",
    "prec_tide1",
    "prec_tide2",
    "prec_tide4",
    "prec_gps",
    "prec_all",
    "prec_made",
    "prec_night",
    "prec_midnight",
    "rapid_static",
    "rapid_static_tide",
    "rapid_static_nosig",
    "rapid_static_nosig_tide",
    "rapid_kine_nosig_tide",
];

/// The stored runs with the ionosphere estimated or from the broadcast model (section 77).
pub const IONOSPHERE_RUNS: [&str; 10] = [
    "stec_str",
    "stec3_str",
    "brdc1_str",
    "brdc3_str",
    "stec_wut",
    "stec_wut5",
    "stec_joz",
    "made_gap",
    "made_delay6",
    "made_delay30",
];

/// The number of epochs from the start that a run has, where it has not all of its file.
fn span(run: &str) -> Option<usize> {
    match run {
        "stec_str" | "brdc1_str" | "brdc3_str" | "stec_joz" => Some(60),
        "stec3_str" | "stec_wut5" => Some(40),
        "stec_wut" => Some(120),
        _ => None,
    }
}

const STR_ROVER: &str = "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx";
const STR_NAV: &str = "rinex/STR100AUS_R_20263000000_01D_MN.rnx";

/// The rover file and the navigation file of a run, below `testdata/`.
fn inputs(run: &str) -> [&'static str; 2] {
    match run {
        "wut_dyn" | "wut_back" | "stec_wut" | "stec_wut5" => [
            "rinex/WUT000XXX_R_20253310857_05M_01S_MO.rnx",
            "rinex/JOZE3310_cut.25P",
        ],
        "stec_joz" => [
            "rinex/JOZE00XXX_R_20253310857_05M_01S_MO.rnx",
            "rinex/JOZE3310_cut.25P",
        ],
        "made_gap" => ["rinex/ppp_made_gap.rnx", STR_NAV],
        "made_delay6" => ["rinex/ppp_made_delay6.rnx", STR_NAV],
        "made_delay30" => ["rinex/ppp_made_delay30.rnx", STR_NAV],
        "made_slip" => ["rinex/ppp_made_slip.rnx", STR_NAV],
        "made_jump" => ["rinex/ppp_made_jump.rnx", STR_NAV],
        "prec_made" => ["rinex/ppp_made_station.rnx", STR_NAV],
        "prec_night" => ["rinex/ppp_made_night.rnx", STR_NAV],
        "prec_midnight" => ["rinex/ppp_made_midnight.rnx", STR_NAV],
        _ => [STR_ROVER, STR_NAV],
    }
}

/// The systems of the bit mask `pos1-navsys`.
fn systems(mask: u32) -> Vec<System> {
    [
        (0x01, System::Gps),
        (0x02, System::Sbas),
        (0x04, System::Glonass),
        (0x08, System::Galileo),
        (0x10, System::Qzss),
        (0x20, System::BeiDou),
        (0x40, System::Navic),
    ]
    .into_iter()
    .filter(|(bit, _)| mask & bit != 0)
    .map(|(_, system)| system)
    .collect()
}

/// A stored run.
pub struct PppRun {
    pub options: PppOptions,
    pub backward: bool,
    /// The epochs in the order of time.
    pub rover: Vec<ObsEpoch>,
    pub nav: Navigation,
}

impl PppRun {
    /// The epochs in the order of the run.
    pub fn epochs(&self) -> Vec<&ObsEpoch> {
        let mut epochs: Vec<&ObsEpoch> = self.rover.iter().collect();
        if self.backward {
            epochs.reverse();
        }
        epochs
    }
}

/// The clock file without the standard deviation of each satellite clock, as the runs
/// `*_nosig*` of the C program read it.
fn without_deviations(text: &str) -> String {
    text.lines()
        .map(|line| match line.strip_prefix("AS ") {
            Some(_) => format!("{}  1{}\n", &line[..34], &line[37..59]),
            None => format!("{line}\n"),
        })
        .collect()
}

/// The precise orbits and clocks of a run, with the antennas of the satellites of the
/// file of the option `file-satantfile` at the time of the first epoch.
fn products(run: &str, files: &Files, first: Time, systems: &[System]) -> PreciseProducts {
    let name = match run {
        "prec_night" => "night_ppp",
        "prec_midnight" => "midnight_ppp",
        _ if run.starts_with("rapid_") => "str1_rapid",
        _ => "str1_ppp",
    };
    let mut clock = read_reference_bytes(&format!("precise/{name}.clk"));
    if run.contains("_nosig") {
        clock = without_deviations(&clock);
    }
    let mut products = PreciseProducts::default();
    let orbits = read_reference_bytes(&format!("precise/{name}.sp3"));
    let orbits = read_sp3(orbits.as_bytes()).expect("orbits");
    products.orbits.add(orbits).expect("orbits");
    let clocks = read_clock(clock.as_bytes()).expect("clocks");
    products.clocks.add(clocks).expect("clocks");
    if let Some(path) = &files.satellite {
        let file = read_antenna_file(testdata(path)).expect(path);
        products.antennas = file.satellite_antennas(first);
        // RTKLIB-EX takes the antennas of the systems of the run only
        products
            .antennas
            .retain(|(satellite, _)| systems.contains(&satellite.system()));
    }
    products
}

fn read_reference_bytes(relative: &str) -> String {
    std::fs::read_to_string(testdata(relative)).expect(relative)
}

/// The antenna files of an option file, below `testdata/`.
#[derive(Default)]
pub struct Files {
    pub satellite: Option<String>,
    pub receiver: Option<String>,
    /// The key `ant1-anttype` is `*`: the antenna and the delta of the header.
    pub header_antenna: bool,
    /// The ocean loading file (key `file-blqfile`), below `testdata/`.
    pub loading: Option<String>,
}

/// The options of the option file of a run. A key that is not read here is an error.
pub fn run_options(run: &str) -> (PppOptions, bool, Files) {
    let text = read_reference_text(&format!("ppp_{run}.conf"));
    let mut o = PppOptions::default();
    let mut backward = false;
    let mut files = Files::default();
    let mut mode = "";
    let mut fixed = [0.0; 3];
    let mut levels = [[0.0; 9]; 4];
    for line in text.lines() {
        let (key, value) = line.split_once('=').expect("key=value");
        let number = || value.parse::<f64>().expect(key);
        match (key, value) {
            ("pos1-posmode", "ppp-kine" | "ppp-static" | "ppp-fixed") => mode = value,
            ("pos1-frequency", "l1") => o.frequencies = 1,
            ("pos1-frequency", "l1+l2") => o.frequencies = 2,
            ("pos1-frequency", "l1+l2+l5") => o.frequencies = 3,
            ("pos1-ionoopt", "brdc") => o.ionosphere = PppIonosphere::Broadcast,
            ("pos1-ionoopt", "est-stec") => o.ionosphere = PppIonosphere::Estimate,
            ("misc-pppopt", _) => {
                let gap = value.strip_prefix("-GAP_RESION=").expect(key);
                o.ionosphere_gap = gap.parse().expect(key);
            }
            ("pos1-elmask", _) => o.elevation_mask = number().to_radians(),
            ("pos1-ionoopt", "dual-freq") => o.ionosphere = PppIonosphere::IonoFree,
            ("pos1-tropopt", _) => {
                o.troposphere = match value {
                    "saas" => PppTroposphere::Saastamoinen,
                    "sbas" => PppTroposphere::Mops,
                    "est-ztd" => PppTroposphere::EstimateZenith,
                    "est-ztdgrad" => PppTroposphere::EstimateZenithAndGradient,
                    _ => panic!("{key}={value}"),
                };
            }
            ("pos1-navsys", _) => o.systems = systems(value.parse().expect(key)),
            ("pos1-dynamics", "on" | "off") => o.dynamics = value == "on",
            ("pos1-sateph", "precise") => o.ephemeris = EphemerisSource::Precise,
            ("pos1-posopt1", "on") => o.satellite_variation = true,
            ("pos1-posopt2", "on") => o.antenna_variation = true,
            ("pos1-posopt3", "on") => o.phase_windup = true,
            ("pos1-posopt4", "on") => o.exclude_eclipsed = true,
            ("pos1-posopt6", "on") => o.day_boundary_reset = true,
            ("pos1-tidecorr", _) => {
                let bits: u8 = value.parse().expect(key);
                o.tides.solid = bits & 1 != 0;
                o.tides.ocean = bits & 2 != 0;
                o.tides.pole = bits & 4 != 0;
            }
            ("file-eopfile", _) => {
                let path = relative(value).expect(key);
                let records = read_erp(read_reference_bytes(&path).as_bytes()).expect(key);
                o.tides.earth_orientation = EarthOrientationTable::try_new(records).expect(key);
            }
            ("file-blqfile", _) => files.loading = relative(value),
            ("file-satantfile", _) => files.satellite = relative(value),
            ("file-rcvantfile", _) => files.receiver = relative(value),
            ("ant1-anttype", "*") => files.header_antenna = true,
            ("pos1-soltype", "backward") => backward = true,
            ("out-outstat", "residual") | ("out-timeform", "tow") => {}
            ("pos1-snrmask_r", "on") => o.snr_mask_rover = true,
            ("ant1-postype", "xyz") => {}
            ("ant1-pos1", _) => fixed[0] = number(),
            ("ant1-pos2", _) => fixed[1] = number(),
            ("ant1-pos3", _) => fixed[2] = number(),
            ("pos2-arthres1", _) => o.position_variance_limit = number(),
            _ => {
                let row = SNR_MASK_KEYS.iter().position(|k| *k == key);
                levels[row.unwrap_or_else(|| panic!("{key}={value}"))] = snr_mask_row(value);
            }
        }
    }
    o.snr_mask = SnrMask::try_new(levels).expect("finite levels");
    o.mode = match mode {
        "ppp-kine" => PppMode::Kinematic,
        "ppp-static" => PppMode::Static,
        "ppp-fixed" => PppMode::Fixed(EcefPosition::from_raw(fixed)),
        _ => panic!("no mode in {run}"),
    };
    (o, backward, files)
}

fn relative(path: &str) -> Option<String> {
    Some(path.strip_prefix("testdata/").expect(path).to_string())
}

pub fn read_ppp_run(run: &str) -> PppRun {
    let (mut options, backward, files) = run_options(run);
    let [rover, nav] = inputs(run);
    let rover = read_obs_file(testdata(rover)).expect(rover);
    let mut nav = read_nav_file(testdata(nav)).expect(nav);
    if options.ephemeris == EphemerisSource::Precise {
        let first = rover.epochs[0].time;
        nav.set_precise(Some(products(run, &files, first, &options.systems)));
    }
    if files.header_antenna {
        let path = files.receiver.as_deref().expect("receiver antenna file");
        let file = read_antenna_file(testdata(path)).expect(path);
        let delta = EnuVector::from_raw([0.0; 3]);
        options.antenna_rover = set_up_antenna("*", delta, &rover.station, &file).antenna;
    }
    if let Some(path) = &files.loading {
        let text = read_reference_bytes(path);
        let station = &rover.station.marker_name;
        options.ocean_loading_rover =
            find_ocean_loading(text.as_bytes(), station).expect("loading file");
        assert!(options.ocean_loading_rover.is_some(), "{station}");
    }
    let mut epochs = rover.epochs;
    if let Some(count) = span(run) {
        epochs.truncate(count);
    }
    PppRun {
        options,
        backward,
        rover: epochs,
        nav,
    }
}

/// What the engine gave in one call.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub result: Result<Solution, Error>,
    pub states: PppStates,
    pub satellites: Vec<SatelliteStatus>,
    pub events: Vec<PppEvent>,
}

/// One call of the engine.
pub fn step(ppp: &mut Ppp, epoch: &ObsEpoch, nav: &Navigation) -> Step {
    Step {
        result: ppp.solve(epoch, nav),
        states: ppp.states(),
        satellites: ppp.satellites(),
        events: ppp.events().to_vec(),
    }
}

/// The engine over all epochs of a run.
pub fn solve_run(run: &PppRun) -> Vec<Step> {
    let mut ppp = Ppp::new(run.options.clone()).expect("options");
    run.epochs()
        .into_iter()
        .map(|epoch| step(&mut ppp, epoch, &run.nav))
        .collect()
}

/// The lines of one epoch of a status file, each split at its commas.
pub fn status_epochs(run: &str) -> Vec<Vec<Vec<String>>> {
    let text = read_reference_text(&format!("ppp_{run}.pos.stat"));
    let mut epochs: Vec<Vec<Vec<String>>> = Vec::new();
    for line in text.lines() {
        let fields: Vec<String> = line.split(',').map(str::to_string).collect();
        if fields[0] == "$POS" {
            epochs.push(Vec::new());
        }
        epochs.last_mut().expect("$POS first").push(fields);
    }
    epochs
}
