//! The one reader of a stored PPP run of the C program (`testdata/reference/commands.txt`,
//! section 76): the option file, the input files, the engine over the epochs and the status
//! file.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use crate::common::{SNR_MASK_KEYS, read_reference_text, snr_mask_row, testdata};
use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::ppp::{
    Ppp, PppEvent, PppIonosphere, PppMode, PppOptions, PppStates, PppTroposphere,
};
use rtklib2_core::rtk::SatelliteStatus;
use rtklib2_core::sat::System;
use rtklib2_core::spp::{SnrMask, Solution};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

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

const STR_ROVER: &str = "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx";
const STR_NAV: &str = "rinex/STR100AUS_R_20263000000_01D_MN.rnx";

/// The rover file and the navigation file of a run, below `testdata/`.
fn inputs(run: &str) -> [&'static str; 2] {
    match run {
        "wut_dyn" | "wut_back" => [
            "rinex/WUT000XXX_R_20253310857_05M_01S_MO.rnx",
            "rinex/JOZE3310_cut.25P",
        ],
        "made_slip" => ["rinex/ppp_made_slip.rnx", STR_NAV],
        "made_jump" => ["rinex/ppp_made_jump.rnx", STR_NAV],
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

/// The options of the option file of a run. A key that is not read here is an error.
pub fn run_options(run: &str) -> (PppOptions, bool) {
    let text = read_reference_text(&format!("ppp_{run}.conf"));
    let mut o = PppOptions::default();
    let mut backward = false;
    let mut mode = "";
    let mut fixed = [0.0; 3];
    let mut levels = [[0.0; 9]; 4];
    for line in text.lines() {
        let (key, value) = line.split_once('=').expect("key=value");
        let number = || value.parse::<f64>().expect(key);
        match (key, value) {
            ("pos1-posmode", "ppp-kine" | "ppp-static" | "ppp-fixed") => mode = value,
            ("pos1-frequency", "l1+l2") => o.frequencies = 2,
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
    (o, backward)
}

pub fn read_ppp_run(run: &str) -> PppRun {
    let (options, backward) = run_options(run);
    let [rover, nav] = inputs(run);
    PppRun {
        options,
        backward,
        rover: read_obs_file(testdata(rover)).expect(rover).epochs,
        nav: read_nav_file(testdata(nav)).expect(nav),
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
