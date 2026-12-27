//! The view "rtklib2": the live position of rtklib2, single point or RTK, next to the
//! receiver solution.
//!
//! [`spp_view`] makes every text of the view from the model, so tests check the texts;
//! [`show`] only draws them. The view makes no request and no status text. It returns the
//! new value of a check box or of the method when the user changed it; the program does
//! the steps.

use std::time::Instant;

use eframe::egui;
use rtklib2_core::Error;
use rtklib2_core::coord::ecef_to_geodetic;
use rtklib2_core::ephemeris::LiveNavigationError;
use rtklib2_core::rtk::{RtkMode, RtkOptions};
use rtklib2_core::sat::System;
use rtklib2_core::spp::{Solution, SolutionStatus, SppOptions};
use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav::NavPvt;
use rtklib2_formats::ubx::rawx::Rawx;
use rtklib2_formats::ubx::sfrbx::Sfrbx;
use rtklib2_stream::session::SessionStats;

use super::dashboard::{LineData, Mark, PlotSpec, line_data, time_plot, x_seconds};
use super::fix::{PVT_DEGREE_DECIMALS, PVT_METRE_DECIMALS, fix_type_text};
use super::{STALE_COLOR, distance_text, marked_state, none_text, place_text, system_name, yes_no};
use crate::app::OUTPUTS_STAY_TEXT;
use crate::compare::Difference;
use crate::history::HISTORY_WINDOW;
use crate::history::{History, RunMark};
use crate::layers::{Mark as StateMark, kind_name};
use crate::live_rtk::{BaseFacts, rtk_options};
use crate::live_spp::{
    Method, Newest, PAIR_GAP, PairView, SppModel, SppRun, SppState, SppSwitch, WEIGHT_SNR_ERROR,
    spp_options,
};
use crate::track::SolutionKind;

/// The text of the check box.
const SWITCH_LABEL: &str = "rtklib2 position";

/// The texts of the two radio buttons of the method.
const SINGLE_LABEL: &str = "Single point";
const RTK_LABEL: &str = "RTK";

/// The hover texts of the two radio buttons, and of the box of the weight while RTK is
/// chosen.
const SINGLE_HOVER: &str = "Uses only the measurements of this receiver.";
const RTK_HOVER: &str = "Also uses the base station of the view Corrections. The \
    corrections need not go to the receiver. Sends nothing to the receiver.";
const WEIGHT_OFF_HOVER: &str = "Only for Single point. RTK weights by elevation.";

/// The text of the check box of the signal strength weight.
const WEIGHT_LABEL: &str = "Weight by signal strength";

/// The state text of a switch that is off.
const OFF_TEXT: &str = "rtklib2 position is off.";

/// The state text of a switch that is on while no port is open or no run exists.
const STARTS_TEXT: &str = "rtklib2 position is on. It starts when a port is open.";

/// The state text of a solution.
const SOLUTION_TEXT: &str = "Solution";

/// The state texts of RTK without base data and without the position of the base.
const WAITS_FOR_BASE_TEXT: &str =
    "Waiting for base data. They come from the caster of the view Corrections.";
const WAITS_FOR_POSITION_TEXT: &str =
    "Waiting for the position of the base station (RTCM 3 message 1005 or 1006).";

/// Existing switch starts a new calculation run; receiver and recording stay active.
const RESTART_TEXT: &str = "Turn rtklib2 position off, then on to start a new run.";

/// The label of the plot and its id.
const PLOT_TITLE: &str = "rtklib2 minus receiver";
const PLOT_ID: &str = "rtklib2_spp_difference";

/// The labels of the marks of the plot: the new method, or the new state of the signal
/// strength weight.
const RTK_MARK: &str = "RTK";
const SINGLE_MARK: &str = "single point";
const WEIGHT_ON_MARK: &str = "weight on";
const WEIGHT_OFF_MARK: &str = "weight off";

/// The id of the grid.
const GRID_ID: &str = "rtklib2_spp_grid";

/// The name of the row of the systems other than GPS that the solution used.
const OTHER_SYSTEMS_NAME: &str = "other systems";

/// Its value when the solution used no system other than GPS and SBAS.
const NO_OTHER_SYSTEM_TEXT: &str = "none";

/// The unit of the plot and of the differences.
const UNIT: &str = "m";

/// The names of the two lines of the plot and their colours (start values,
/// `untested`).
const HORIZONTAL_NAME: &str = "H";
const UP_NAME: &str = "U";
const HORIZONTAL_COLOR: egui::Color32 = egui::Color32::from_rgb(66, 133, 244);
const UP_COLOR: egui::Color32 = egui::Color32::from_rgb(244, 160, 0);

/// Decimals of the time of week of an epoch in s (start value, `untested`).
const TOW_DECIMALS: usize = 3;

/// Decimals of `dt` in ms (start value, `untested`).
const DT_DECIMALS: usize = 1;

/// Decimals of the gap in the no-pair text in ms: as `dt` (start value).
const GAP_DECIMALS: usize = DT_DECIMALS;

/// Decimals of the age of the base data in s and of the ratio (start values,
/// `untested`).
const AGE_DECIMALS: usize = 1;
const RATIO_DECIMALS: usize = 1;

/// The steps of one second and of the ratio one that their decimals show.
const AGE_STEPS: f64 = 10.0;
const RATIO_STEPS: f64 = 10.0;

/// The value of the row "ratio" of a solution without one.
const NO_RATIO_TEXT: &str = "none";

/// Decimals of the elevation mask in degrees: the mask is a whole number of degrees.
const MASK_DECIMALS: usize = 0;

/// Milliseconds in a second.
const MS_PER_SECOND: f64 = 1000.0;

/// A box or a radio button that the user changed, with its new value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchChange {
    /// The box "rtklib2 position".
    Run(bool),
    /// The method: RTK (true) or single point.
    Method(bool),
    /// The box of the signal strength weight.
    Weight(bool),
}

/// The texts of the view.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SppView {
    /// The options of the run whose values are shown; without one, of the box.
    pub(crate) options: String,
    /// The store of ephemerides; only while a run exists.
    pub(crate) ephemerides: Option<String>,
    /// The Klobuchar parameters; only while a run exists.
    pub(crate) klobuchar: Option<String>,
    /// The state text.
    pub(crate) state: String,
    /// The type of an RTK solution: its mark stands before the state text.
    pub(crate) mark: Option<SolutionKind>,
    /// The rows of the grid: name and value. Empty before the first epoch.
    pub(crate) rows: Vec<(&'static str, String)>,
    /// The values are older than the stale limit.
    pub(crate) grey: bool,
    /// The plot is drawn.
    pub(crate) plot: bool,
}

/// The options as a text: "GPS, GLONASS, Galileo, QZSS, BeiDou, elevation mask 15 deg,
/// RAIM off, weight by elevation", or at the end "weight by elevation and signal strength
/// (0.01 m at 52 dB-Hz)".
fn options_text(options: &SppOptions) -> String {
    let systems: Vec<&str> = options
        .systems
        .iter()
        .map(|system| system_name(Some(*system)))
        .collect();
    let weight = if options.snr_error > 0.0 {
        format!(
            "elevation and signal strength ({} m at {} dB-Hz)",
            options.snr_error, options.snr_max
        )
    } else {
        "elevation".to_owned()
    };
    format!(
        "{}, elevation mask {:.MASK_DECIMALS$} deg, RAIM {}, weight by {weight}",
        systems.join(", "),
        options.elevation_mask.to_degrees(),
        if options.raim { "on" } else { "off" }
    )
}

/// The options of RTK as a text: "RTK kinematic, GPS, GLONASS, Galileo, BeiDou, 2
/// frequencies, elevation mask 15 deg, weight by elevation, base data at most 30 s
/// old".
fn rtk_options_text(options: &RtkOptions) -> String {
    let mode = match options.mode {
        RtkMode::Kinematic => "kinematic",
        RtkMode::Static => "static",
        // `RtkMode` is `#[non_exhaustive]`.
        _ => "other mode",
    };
    let systems: Vec<&str> = options
        .systems
        .iter()
        .map(|system| system_name(Some(*system)))
        .collect();
    let weight = if options.snr_error > 0.0 {
        "elevation and signal strength"
    } else {
        "elevation"
    };
    format!(
        "RTK {mode}, {}, {} frequencies, elevation mask {:.MASK_DECIMALS$} deg, weight by \
         {weight}, base data at most {} s old",
        systems.join(", "),
        options.frequencies,
        options.elevation_mask.to_degrees(),
        options.max_age
    )
}

/// `value` with `decimals`. A value that rounds to zero has no minus sign.
fn fixed_text(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => text,
    }
}

/// A length in m with the decimals of a NAV-PVT length.
fn metres_text(value: f64) -> String {
    fixed_text(value, PVT_METRE_DECIMALS)
}

/// The age of base data in s. An age above the limit is rounded up, so that it never
/// shows as the limit.
fn age_text(age: f64) -> String {
    let age = if age > rtk_options().rtk.max_age {
        (age * AGE_STEPS).ceil() / AGE_STEPS
    } else {
        age
    };
    fixed_text(age, AGE_DECIMALS)
}

/// A position: latitude and longitude in degrees, the height above the ellipsoid in m.
fn position_text(lat_deg: f64, lon_deg: f64, height_m: f64) -> String {
    format!(
        "{}, height {} {UNIT}",
        place_text(lat_deg, lon_deg, PVT_DEGREE_DECIMALS),
        metres_text(height_m)
    )
}

/// The text of a difference: "E 0.750 m N -2.450 m U 1.770 m H 2.560 m 3D 3.100 m".
fn difference_text(difference: &Difference) -> String {
    format!(
        "E {} {UNIT} N {} {UNIT} U {} {UNIT} H {} {UNIT} 3D {} {UNIT}",
        metres_text(difference.east),
        metres_text(difference.north),
        metres_text(difference.up),
        metres_text(difference.horizontal()),
        metres_text(difference.length()),
    )
}

/// The text of the solution row: position, quality, satellites, deviations, RAIM.
fn solution_text(solution: &Solution) -> String {
    let geodetic = ecef_to_geodetic(&solution.position);
    let deviations = solution.enu_deviations();
    let mut parts = vec![
        position_text(
            geodetic.latitude_rad().to_degrees(),
            geodetic.longitude_rad().to_degrees(),
            geodetic.height_m(),
        ),
        format!(
            "Q {}{}",
            solution.status.q(),
            // A word only for the types that a run of this view gives.
            match solution.status {
                SolutionStatus::Single => " single",
                SolutionStatus::Float => " float",
                SolutionStatus::Fix => " fix",
                // RTK with too few carrier phases; the word of the map.
                SolutionStatus::Dgps => " corrected",
                _ => "",
            }
        ),
        format!("ns {}", solution.satellites),
        format!(
            "sd E {} N {} U {} {UNIT}",
            metres_text(deviations.east),
            metres_text(deviations.north),
            metres_text(deviations.up)
        ),
    ];
    if let Some(satellite) = solution.raim_excluded {
        parts.push(format!("RAIM excluded {satellite}"));
    }
    parts.join(", ")
}

/// The text of the store: "ephemerides: GPS 9, Galileo 4", or "ephemerides: none".
fn ephemerides_text(spp: &SppModel) -> String {
    let systems = &spp.store().systems;
    if systems.is_empty() {
        return "ephemerides: none".to_owned();
    }
    let parts: Vec<String> = systems
        .iter()
        .map(|(system, count)| format!("{} {count}", system_name(Some(*system))))
        .collect();
    format!("ephemerides: {}", parts.join(", "))
}

/// The text of the counters of the library session.
fn library_text(stats: SessionStats) -> String {
    format!(
        "bad messages {}, {} without an epoch {}, dropped subframes {}",
        stats.bad_messages,
        Rawx::NAME,
        stats.rawx_without_epoch,
        stats.dropped_subframes
    )
}

/// The text that says that no NAV-PVT is within the gap.
fn no_pair_text() -> String {
    format!(
        "No {} with gnssFixOK within {:.GAP_DECIMALS$} ms of this epoch",
        NavPvt::NAME,
        PAIR_GAP.as_secs_f64() * MS_PER_SECOND
    )
}

/// The systems other than GPS and SBAS that the solution used (`Solution::time_offsets`),
/// in the order of `System`: "GLONASS, Galileo, BeiDou", or "none". No field of the
/// solution names GPS.
fn other_systems_text(solution: &Solution) -> String {
    let mut systems: Vec<System> = solution
        .time_offsets
        .iter()
        .map(|offset| offset.system)
        .collect();
    systems.sort();
    if systems.is_empty() {
        return NO_OTHER_SYSTEM_TEXT.to_owned();
    }
    let names: Vec<&str> = systems
        .into_iter()
        .map(|system| system_name(Some(system)))
        .collect();
    names.join(", ")
}

/// The value of the row "receiver": its position, its fix type, with what corrections
/// say, and the time between the two epochs.
fn receiver_text(pair: &PairView) -> String {
    let corrected = match pair.kind {
        SolutionKind::Fix => ", RTK fix",
        SolutionKind::Float => ", RTK float",
        SolutionKind::Corrected => ", with corrections",
        SolutionKind::Single | SolutionKind::Other => "",
    };
    format!(
        "{}, {}{corrected}, dt {:.DT_DECIMALS$} ms",
        position_text(
            pair.receiver.lat_deg,
            pair.receiver.lon_deg,
            pair.receiver.height_m
        ),
        fix_type_text(pair.fix_type),
        pair.dt_s * MS_PER_SECOND
    )
}

/// The value of the row "ratio": the ratio of the newest solution and the ratio that a
/// fix needs.
fn ratio_text(solution: &Solution) -> String {
    match solution.ratio.filter(|&ratio| ratio > 0.0) {
        Some(ratio) => {
            let needed = rtk_options().rtk.ambiguity.ratio_threshold;
            // Rounded down: a ratio under the limit never shows as the limit.
            let ratio = (ratio * RATIO_STEPS).floor() / RATIO_STEPS;
            format!("{ratio:.RATIO_DECIMALS$}, a fix needs {needed:.RATIO_DECIMALS$}")
        }
        None => NO_RATIO_TEXT.to_owned(),
    }
}

/// The value of the row "base"; `None` before the newest epoch used a base epoch.
fn base_text(base: BaseFacts) -> Option<String> {
    let mut text = format!(
        "data {} s old, {} satellites",
        age_text(base.age_s?),
        base.satellites?
    );
    if let Some(distance) = base.baseline_m {
        text.push_str(&format!(", {} away", distance_text(distance)));
    }
    Some(text)
}

/// The rows of the grid for the newest epoch. `rtk`: the run is RTK.
fn rows_of(newest: &Newest, spp: &SppModel, rtk: bool) -> Vec<(&'static str, String)> {
    let (week, tow) = newest.time.to_gps_week();
    let mut rows = vec![("Epoch", format!("GPS week {week}, {tow:.TOW_DECIMALS$} s"))];
    let solution = newest.result.as_ref().ok();
    if let Some(solution) = solution {
        rows.push(("rtklib2", solution_text(solution)));
        // The time offsets of an RTK solution can be those of an earlier epoch.
        if rtk {
            rows.push(("ratio", ratio_text(solution)));
        } else {
            rows.push((OTHER_SYSTEMS_NAME, other_systems_text(solution)));
        }
    }
    if let Some(text) = spp.base().and_then(base_text) {
        rows.push(("base", text));
    }
    if solution.is_some() {
        match &newest.pair {
            Some(pair) => {
                rows.push(("receiver", receiver_text(pair)));
                rows.push(("difference", difference_text(&pair.difference)));
            }
            None => {
                rows.push(("receiver", no_pair_text()));
                rows.push(("difference", String::new()));
            }
        }
    }
    let counts = spp.counts();
    let fixed = if rtk {
        format!(" ({} fix)", counts.fixed)
    } else {
        String::new()
    };
    rows.push((
        "epochs",
        format!(
            "{} with a solution{fixed}, {} without, {} paired",
            counts.with_solution, counts.without_solution, counts.paired
        ),
    ));
    let mut library = library_text(spp.stats().unwrap_or_default());
    if let Some(base) = spp.base() {
        library.push_str(&format!(
            ", base: bad messages {}, before the first epoch {}",
            base.bad_messages, base.without_time
        ));
    }
    rows.push(("library", library));
    rows
}

/// The state text of a newest epoch without a solution though orbits are known.
fn no_solution_text(error: &Error) -> String {
    match error {
        Error::AgeOfDifferential { age } if *age > 0.0 => format!(
            "No solution: the base data are {} s old, the limit is {} s. See the view \
             Corrections.",
            age_text(*age),
            rtk_options().rtk.max_age
        ),
        // The `Display` text of the library, never `Debug`.
        _ => format!("No solution: {error}"),
    }
}

/// The texts of the view. `switch` holds the check boxes; `connected` tells whether a
/// port is open.
pub(crate) fn spp_view(
    spp: &SppModel,
    switch: &SppSwitch,
    connected: bool,
    now: Instant,
) -> SppView {
    let switch_on = switch.is_on();
    let method = spp
        .run()
        .filter(|_| switch_on)
        .map_or(switch.method(), SppRun::method);
    let rtk = method == Method::Rtk;
    let mut view = SppView {
        options: match method {
            Method::Single { weighted } => options_text(&spp_options(weighted)),
            Method::Rtk => rtk_options_text(&rtk_options().rtk),
        },
        ephemerides: None,
        klobuchar: None,
        state: OFF_TEXT.to_owned(),
        mark: None,
        rows: Vec::new(),
        grey: false,
        plot: false,
    };
    let state = spp.state(switch_on, connected);
    if state == SppState::Off {
        return view;
    }
    if spp.run().is_some() {
        view.ephemerides = Some(ephemerides_text(spp));
        view.klobuchar = Some(format!("Klobuchar: {}", yes_no(spp.store().klobuchar)));
        view.plot = true;
    }
    if let Some(error) = spp.stopped() {
        let reason = match error {
            LiveNavigationError::MissingHistory { .. } => {
                "epoch needs discarded navigation history"
            }
            LiveNavigationError::HistoryFull { .. } => "live navigation history is full",
            LiveNavigationError::InvalidTime => "invalid observation time",
            LiveNavigationError::InvalidRecord { .. } => "invalid navigation record",
            LiveNavigationError::InvalidKlobuchar => "invalid Klobuchar values",
            _ => "live navigation error",
        };
        view.state = format!("Calculation stopped: {reason}. {RESTART_TEXT}");
        view.plot = false;
        return view;
    }
    let result = spp.newest().map(|newest| &newest.result);
    view.state = match state {
        SppState::WaitsForMeasurements => format!("Waiting for {}", Rawx::NAME),
        SppState::Solution => match result {
            Some(Ok(solution)) if rtk => {
                let kind = SolutionKind::of(solution.status);
                view.mark = Some(kind);
                format!("{SOLUTION_TEXT}: {}", kind_name(kind))
            }
            _ => SOLUTION_TEXT.to_owned(),
        },
        SppState::WaitsForBase => WAITS_FOR_BASE_TEXT.to_owned(),
        SppState::WaitsForBasePosition => WAITS_FOR_POSITION_TEXT.to_owned(),
        SppState::WaitsForOrbits => format!("Waiting for ephemerides ({})", Sfrbx::NAME),
        SppState::BaseTooOld | SppState::NoSolution | SppState::NoBaseSolution => result
            .and_then(|result| result.as_ref().err())
            .map_or_else(String::new, no_solution_text),
        SppState::NotStarted | SppState::Off | SppState::Stopped => STARTS_TEXT.to_owned(),
    };
    // Without an open port the kept values stay and turn grey.
    if let Some(newest) = spp.newest() {
        view.rows = rows_of(newest, spp, rtk);
        view.grey = spp.is_grey(now);
    }
    view
}

/// The hover text of the box of the signal strength weight.
fn weight_hover_text() -> String {
    format!(
        "Gives weak signals less weight. Uses the RTKLIB-EX option stats-errsnr = \
         {WEIGHT_SNR_ERROR} m, which is off by default there. Sends nothing to the receiver."
    )
}

/// The hover text of the check box.
fn hover_text() -> String {
    format!(
        "Solves each epoch with rtklib2 and compares it with {}. Turns on \
         {} and {} in RAM. {OUTPUTS_STAY_TEXT}",
        NavPvt::NAME,
        Rawx::NAME,
        Sfrbx::NAME
    )
}

/// A value of the grid. It wraps: a value on one line would make the view wider than the
/// window.
fn wrapped_value(ui: &mut egui::Ui, value: &str, grey: bool) {
    let text = egui::RichText::new(value);
    let text = if grey { text.color(STALE_COLOR) } else { text };
    ui.add(egui::Label::new(text).wrap());
}

/// What the difference plot shows: the lines and the marks of the method.
struct DifferencePlot {
    horizontal: LineData,
    up: LineData,
    marks: Vec<Mark>,
}

/// The label of a mark and whether its line is dashed.
fn mark_label(mark: &RunMark) -> (&'static str, bool) {
    match (mark.before, mark.now) {
        (_, Method::Rtk) => (RTK_MARK, false),
        (Method::Rtk, _) => (SINGLE_MARK, false),
        (_, Method::Single { weighted: true }) => (WEIGHT_ON_MARK, false),
        (_, Method::Single { weighted: false }) => (WEIGHT_OFF_MARK, true),
    }
}

/// The difference plot as seen at `view_time`. The newest values of the title are
/// only those of the run since the last change of the method.
fn difference_plot(history: &History, view_time: Instant) -> DifferencePlot {
    let line = |pick: fn(&Difference) -> f64| {
        let samples = history.differences(view_time);
        let mut data = line_data(samples.map(|(at, d)| (*at, Some(pick(d)))), view_time);
        let changed = history.run_changed_at();
        data.newest = data.newest.filter(|n| changed.is_none_or(|at| n.0 > at));
        data
    };
    let marks = history
        .run_marks(view_time)
        .map(|mark| {
            let (text, dashed) = mark_label(mark);
            Mark {
                x: x_seconds(mark.at, view_time),
                text,
                dashed,
            }
        })
        .collect();
    DifferencePlot {
        horizontal: line(Difference::horizontal),
        up: line(|d| d.up),
        marks,
    }
}

/// Where the data of the view comes from.
#[derive(Clone, Copy)]
pub(crate) enum Feed {
    /// The port of a receiver, which may be open.
    Port { connected: bool },
    /// A recording; `has_epochs`: rtklib2 had an epoch somewhere in it; `unweighted`:
    /// it has a track without the weight too.
    Recording { has_epochs: bool, unweighted: bool },
}

/// Draws the boxes and the radio buttons of a live receiver. Returns what the user
/// changed.
fn switches(ui: &mut egui::Ui, switch: &SppSwitch) -> Option<SwitchChange> {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        let mut on = switch.is_on();
        let response = ui
            .checkbox(&mut on, SWITCH_LABEL)
            .on_hover_text(hover_text());
        if response.changed() {
            change = Some(SwitchChange::Run(on));
        }
        for (rtk, label, hover) in [
            (false, SINGLE_LABEL, SINGLE_HOVER),
            (true, RTK_LABEL, RTK_HOVER),
        ] {
            let response = ui.radio(switch.is_rtk() == rtk, label);
            if response.on_hover_text(hover).clicked() {
                change = Some(SwitchChange::Method(rtk));
            }
        }
        let mut weighted = switch.is_weighted();
        let weight = egui::Checkbox::new(&mut weighted, WEIGHT_LABEL);
        let response = ui
            .add_enabled(!switch.is_rtk(), weight)
            .on_hover_text(weight_hover_text())
            .on_disabled_hover_text(WEIGHT_OFF_HOVER);
        if response.changed() {
            change = Some(SwitchChange::Weight(weighted));
        }
    });
    change
}

/// Draws the view. Returns what the user changed. The program does the
/// steps; nothing here makes a request.
pub(crate) fn show(
    ui: &mut egui::Ui,
    spp: &SppModel,
    history: &History,
    switch: &SppSwitch,
    feed: Feed,
    view_time: Instant,
    now: Instant,
) -> Option<SwitchChange> {
    let recording = matches!(feed, Feed::Recording { .. });
    let view = match feed {
        Feed::Port { connected } => spp_view(spp, switch, connected, now),
        Feed::Recording { has_epochs, .. } => recorded_view(spp, switch, has_epochs, now),
    };
    let mut change = None;
    // A low window scrolls the view: the plot lies below the rows.
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if recording {
                ui.label(RECORDED_TEXT);
                if matches!(
                    feed,
                    Feed::Recording {
                        unweighted: true,
                        ..
                    }
                ) {
                    ui.label(UNWEIGHTED_TEXT);
                }
            } else {
                change = switches(ui, switch);
            }
            ui.label(&view.options);
            if view.ephemerides.is_some() {
                ui.horizontal_wrapped(|ui| {
                    for text in [&view.ephemerides, &view.klobuchar].into_iter().flatten() {
                        ui.label(text);
                    }
                });
            }
            match view.mark {
                Some(kind) => marked_state(ui, StateMark::Circle, kind, &view.state),
                None => {
                    ui.label(&view.state);
                }
            }
            if !view.rows.is_empty() {
                egui::Grid::new(GRID_ID)
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (name, value) in &view.rows {
                            ui.label(*name);
                            wrapped_value(ui, value, view.grey);
                            ui.end_row();
                        }
                    });
            }
            if view.plot {
                let plot = difference_plot(history, view_time);
                // Shown in the title of the plot while no pair exists.
                let no_pair = none_text("pair", recording).to_lowercase();
                time_plot(
                    ui,
                    &PlotSpec {
                        id: PLOT_ID,
                        title: PLOT_TITLE,
                        decimals: PVT_METRE_DECIMALS,
                        unit: UNIT,
                        empty_text: &no_pair,
                        marks: &plot.marks,
                        recorded: recording,
                        window: HISTORY_WINDOW,
                        axis_width: None,
                    },
                    &[
                        (HORIZONTAL_NAME, &plot.horizontal, HORIZONTAL_COLOR),
                        (UP_NAME, &plot.up, UP_COLOR),
                    ],
                    now,
                );
            }
        });
    change
}

/// Said of a recording in place of the two boxes.
const RECORDED_TEXT: &str = "Computed when the recording was opened, weight by signal strength on.";
/// Said of a recording that also has a track without the weight.
pub(crate) const UNWEIGHTED_TEXT: &str =
    "The track without the weight is on the map and in the plots.";
/// Said of a recording that gave rtklib2 no epoch.
const NO_RAW_TEXT: &str = "No raw measurements in this recording. Turn on raw \
    measurements in RAM before you record.";

/// Said of a recording with measurements and no whole orbit data.
const NO_ORBITS_TEXT: &str = "Not enough orbit data (RXM-SFRBX) in this recording up to \
    this time for a solution.";

/// Said of a moment before the first epoch of rtklib2.
const NO_EPOCH_YET_TEXT: &str = "No raw measurements in this recording up to this time.";

/// The texts of the view of a recording: as of a run with an open port, but nothing
/// that waits for more data or asks to start again. `has_epochs`: the recording has an
/// epoch at another time, if not at this one.
fn recorded_view(spp: &SppModel, switch: &SppSwitch, has_epochs: bool, now: Instant) -> SppView {
    let mut view = spp_view(spp, switch, true, now);
    if spp.newest().is_none() && spp.stopped().is_none() {
        let text = if has_epochs {
            NO_EPOCH_YET_TEXT
        } else {
            NO_RAW_TEXT
        };
        text.clone_into(&mut view.state);
    } else if spp.state(switch.is_on(), true) == SppState::WaitsForOrbits {
        NO_ORBITS_TEXT.clone_into(&mut view.state);
    } else if let Some(reason) = view.state.strip_suffix(RESTART_TEXT) {
        view.state = reason.trim_end().to_owned();
    }
    view
}

/// The texts of the view of a recording, for the tests of its moments.
#[cfg(test)]
pub(crate) fn recorded_text(spp: &SppModel, now: Instant) -> String {
    let mut switch = SppSwitch::new();
    let _ = switch.set(true, false);
    let view = recorded_view(spp, &switch, true, now);
    format!("{} {:?} {}", view.state, view.rows, view.grey)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rtklib2_core::Error;
    use rtklib2_formats::ubx::nav::{CarrierSolution, FixType};
    use rtklib2_stream::session::SessionEvent;

    use super::*;
    use crate::live_spp::StoreSummary;
    use crate::live_spp::tests::{
        ecef, epoch_time, failed, live, pvt, solution, solved, solved_with_offsets, started, update,
    };
    use crate::panels::dashboard::lines_are_grey;

    /// Marks that the weight is now `on`.
    fn weight(history: &mut History, at: Instant, on: bool) {
        let single = |weighted| Method::Single { weighted };
        history.mark_run(at, single(!on), single(on));
    }

    /// The check boxes with the switch `on` and no weight.
    fn boxes(on: bool) -> SppSwitch {
        weighted_boxes(on, false)
    }

    /// The check boxes with these values.
    fn weighted_boxes(on: bool, weighted: bool) -> SppSwitch {
        let mut switch = SppSwitch::new();
        switch.set(on, false);
        switch.set_weight(weighted, false);
        switch
    }

    /// An update with a GPS store of 9 satellites and a Galileo one of 4.
    fn with_store(
        events: Vec<rtklib2_stream::session::SessionEvent>,
        at: Instant,
    ) -> crate::live_spp::SppUpdate {
        let mut update = update(1, events, at);
        update.store = StoreSummary {
            systems: vec![(System::Gps, 9), (System::Galileo, 4)],
            klobuchar: true,
        };
        update
    }

    // Samples at 0 and 1 s, weight off at 2 s, a sample at 3 s, weight on at 4 s, and
    // then a sample at 5 s.
    #[test]
    fn the_title_takes_no_value_from_before_the_last_change() {
        let base = Instant::now();
        let at = |s| base + Duration::from_secs(s);
        let difference = Difference {
            east: 3.0,
            north: 4.0,
            up: 1.0,
        };
        let mut history = History::default();
        history.push_difference(at(0), difference);
        history.push_difference(at(1), difference);
        weight(&mut history, at(2), false);
        history.push_difference(at(3), difference);
        weight(&mut history, at(4), true);
        let plot = difference_plot(&history, at(4));
        assert_eq!(plot.horizontal.newest, None);
        assert_eq!(plot.up.newest, None);
        assert_eq!(
            plot.horizontal.points,
            [[-4.0, 5.0], [-3.0, 5.0], [-1.0, 5.0]]
        );
        let mark = |x, text, dashed| Mark { x, text, dashed };
        assert_eq!(
            plot.marks,
            [
                mark(-2.0, "weight off", true),
                mark(0.0, "weight on", false)
            ]
        );
        history.push_difference(at(5), difference);
        let plot = difference_plot(&history, at(5));
        assert_eq!(plot.horizontal.newest, Some((at(5), 5.0)));
        assert_eq!(plot.up.newest, Some((at(5), 1.0)));
    }

    // Samples of the run before at 0 and 1 s, a change at 2 s and no new pair: the old
    // points turn grey 3 s after the last one, and the title has no value of them.
    #[test]
    fn old_points_turn_grey_while_no_pair_comes_after_a_change() {
        let base = Instant::now();
        let at = |s| base + Duration::from_secs(s);
        let difference = Difference {
            east: 3.0,
            north: 4.0,
            up: 1.0,
        };
        let mut history = History::default();
        history.push_difference(at(0), difference);
        history.push_difference(at(1), difference);
        weight(&mut history, at(2), false);
        for (now, grey) in [(3, false), (5, true)] {
            let plot = difference_plot(&history, at(now));
            let lines = [&plot.horizontal, &plot.up];
            assert_eq!(lines_are_grey(lines, at(now)), grey, "{now} s");
            assert_eq!(lines.map(|line| line.newest), [None, None]);
        }
    }

    /// An RTK model that had one update with these events and facts, and the check
    /// boxes with RTK chosen.
    fn rtk_run(
        events: Vec<rtklib2_stream::session::SessionEvent>,
        base: BaseFacts,
        at: Instant,
    ) -> (SppModel, SppSwitch) {
        let run = SppRun::test_rtk(1);
        let mut model = SppModel::new();
        model.start(run);
        let mut update = with_store(events, at);
        update.run = run;
        update.base = Some(base);
        model.on_update(update);
        let mut switch = boxes(true);
        switch.set_method(true, false);
        (model, switch)
    }

    /// An epoch with a solution of this status, age and ratio.
    fn rtk_solved(status: SolutionStatus, ratio: Option<f64>) -> SessionEvent {
        let time = epoch_time(2.0);
        let mut made = solution(time, ecef(0.0, 0.0, 0.0));
        made.status = status;
        made.ratio = ratio;
        SessionEvent::Epoch {
            time,
            result: Ok(made),
        }
    }

    #[test]
    fn the_options_of_rtk_are_those_of_the_session() {
        let now = Instant::now();
        let (model, switch) = rtk_run(Vec::new(), BaseFacts::default(), now);
        assert_eq!(
            spp_view(&model, &switch, true, now).options,
            "RTK kinematic, GPS, GLONASS, Galileo, BeiDou, 2 frequencies, elevation mask \
             15 deg, weight by elevation, base data at most 30 s old"
        );
    }

    #[test]
    fn the_state_texts_of_rtk() {
        let now = Instant::now();
        let age = |age| Error::AgeOfDifferential { age };
        for (error, text) in [
            (
                Error::NoBaseObservations,
                "Waiting for base data. They come from the caster of the view Corrections.",
            ),
            (
                Error::BasePositionUnknown,
                "Waiting for the position of the base station (RTCM 3 message 1005 or 1006).",
            ),
            (
                age(31.4),
                "No solution: the base data are 31.4 s old, the limit is 30 s. See the \
                 view Corrections.",
            ),
            (
                age(30.06),
                "No solution: the base data are 30.1 s old, the limit is 30 s. See the \
                 view Corrections.",
            ),
            (
                age(-31.0),
                "No solution: age of differential error: -31.0 s",
            ),
            (
                Error::NoCommonSatellites,
                "No solution: no common satellite",
            ),
        ] {
            let (model, switch) = rtk_run(vec![failed(1.0, error)], BaseFacts::default(), now);
            let view = spp_view(&model, &switch, true, now);
            assert_eq!((view.state.as_str(), view.mark), (text, None));
        }
        for (status, text, kind) in [
            (SolutionStatus::Fix, "Solution: fix", SolutionKind::Fix),
            (
                SolutionStatus::Float,
                "Solution: float",
                SolutionKind::Float,
            ),
        ] {
            let events = vec![rtk_solved(status, None)];
            let (model, switch) = rtk_run(events, BaseFacts::default(), now);
            let view = spp_view(&model, &switch, true, now);
            assert_eq!((view.state.as_str(), view.mark), (text, Some(kind)));
        }
    }

    #[test]
    fn the_rows_of_rtk() {
        let now = Instant::now();
        let facts = BaseFacts {
            satellites: Some(24),
            position_known: true,
            age_s: Some(1.24),
            baseline_m: Some(12_340.0),
            bad_messages: 1,
            without_time: 2,
        };
        let events = vec![rtk_solved(SolutionStatus::Float, Some(1.83))];
        let (mut model, switch) = rtk_run(events, facts, now);
        let mut fix = pvt(2000, true, Some(0.0));
        fix.fix_type = FixType::Fix3D;
        fix.carrier_solution = CarrierSolution::Float;
        model.observe_fix(&live(fix, now));
        let view = spp_view(&model, &switch, true, now);
        let names: Vec<&str> = view.rows.iter().map(|row| row.0).collect();
        assert_eq!(
            names,
            [
                "Epoch",
                "rtklib2",
                "ratio",
                "base",
                "receiver",
                "difference",
                "epochs",
                "library"
            ]
        );
        let value = |name| &view.rows.iter().find(|row| row.0 == name).unwrap().1;
        assert!(
            value("rtklib2").contains(", Q 2 float, ns 9, sd E "),
            "{:?}",
            view.rows
        );
        assert_eq!(value("ratio"), "1.8, a fix needs 3.0");
        assert_eq!(value("base"), "data 1.2 s old, 24 satellites, 12.3 km away");
        assert!(value("receiver").contains(", RTK float, dt 0.0 ms"));
        assert_eq!(
            value("epochs"),
            "1 with a solution (0 fix), 0 without, 1 paired"
        );
        assert!(value("library").ends_with(", base: bad messages 1, before the first epoch 2"));
        // Without a solution the row of the base stays, without a distance.
        let facts = BaseFacts {
            baseline_m: None,
            ..facts
        };
        let events = vec![failed(1.0, Error::NoCommonSatellites)];
        let (model, switch) = rtk_run(events, facts, now);
        let view = spp_view(&model, &switch, true, now);
        let names: Vec<&str> = view.rows.iter().map(|row| row.0).collect();
        assert_eq!(names, ["Epoch", "base", "epochs", "library"]);
        assert_eq!(view.rows[1].1, "data 1.2 s old, 24 satellites");
    }

    #[test]
    fn a_ratio_of_zero_or_none_is_none() {
        for ratio in [None, Some(0.0)] {
            let mut made = solution(epoch_time(1.0), [0.0; 3]);
            made.ratio = ratio;
            assert_eq!(ratio_text(&made), "none");
        }
    }

    // The state text of every state.
    #[test]
    fn the_state_texts_follow_the_record() {
        let now = Instant::now();
        let idle = SppModel::new();
        assert_eq!(
            spp_view(&idle, &boxes(false), false, now).state,
            "rtklib2 position is off."
        );
        // Off with a run: still off.
        assert_eq!(
            spp_view(&started(), &boxes(false), true, now).state,
            OFF_TEXT
        );
        assert_eq!(
            spp_view(&idle, &boxes(true), false, now).state,
            "rtklib2 position is on. It starts when a port is open."
        );
        assert_eq!(
            spp_view(&started(), &boxes(true), false, now).state,
            "rtklib2 position is on. It starts when a port is open."
        );
        // With an epoch kept and no open port the text says so; the rows stay and are
        // grey once the epoch is stale.
        let mut kept = started();
        kept.on_update(update(1, vec![solved(1.0, ecef(0.0, 0.0, 0.0))], now));
        let later = now + Duration::from_millis(3001);
        let view = spp_view(&kept, &boxes(true), false, later);
        assert_eq!(view.state, STARTS_TEXT);
        assert!(!view.rows.is_empty(), "the rows stay");
        assert!(view.grey, "and are grey");
        assert_eq!(spp_view(&kept, &boxes(true), true, later).state, "Solution");
        assert_eq!(
            spp_view(&idle, &boxes(true), true, now).state,
            "rtklib2 position is on. It starts when a port is open.",
            "no run"
        );
        let mut model = started();
        assert_eq!(
            spp_view(&model, &boxes(true), true, now).state,
            "Waiting for RXM-RAWX"
        );
        // An error and no record of a listed system: waiting for ephemerides.
        let error = Error::TooFewSatellites { used: 3 };
        model.on_update(update(1, vec![failed(1.0, error.clone())], now));
        assert_eq!(
            spp_view(&model, &boxes(true), true, now).state,
            "Waiting for ephemerides (RXM-SFRBX)"
        );
        // A NavIC record is not a record of a listed system.
        let mut navic = update(1, vec![failed(1.5, error.clone())], now);
        navic.store = StoreSummary {
            systems: vec![(System::Navic, 2)],
            klobuchar: false,
        };
        model.on_update(navic);
        assert_eq!(
            spp_view(&model, &boxes(true), true, now).state,
            "Waiting for ephemerides (RXM-SFRBX)"
        );
        // A Galileo record is a record of a listed system now (five systems): the reason
        // of the library, as `Display` gives it.
        let mut galileo = update(1, vec![failed(2.0, error.clone())], now);
        galileo.store = StoreSummary {
            systems: vec![(System::Galileo, 4)],
            klobuchar: false,
        };
        model.on_update(galileo);
        assert_eq!(
            spp_view(&model, &boxes(true), true, now).state,
            "No solution: too few satellites: 3 used"
        );
        // GPS records: the reason of the library, as `Display` gives it.
        model.on_update(with_store(vec![failed(3.0, error)], now));
        assert_eq!(
            spp_view(&model, &boxes(true), true, now).state,
            "No solution: too few satellites: 3 used"
        );
        model.on_update(with_store(
            vec![failed(4.0, Error::BadGeometry { gdop: None })],
            now,
        ));
        assert_eq!(
            spp_view(&model, &boxes(true), true, now).state,
            "No solution: bad satellite geometry: GDOP not available"
        );
        model.on_update(with_store(vec![solved(5.0, ecef(0.0, 0.0, 0.0))], now));
        assert_eq!(spp_view(&model, &boxes(true), true, now).state, "Solution");
    }

    // With too few carrier phases RTK gives code measurements only: the state line and
    // the row say the word of the map.
    #[test]
    fn a_code_solution_of_rtk_is_named_corrected() {
        let now = Instant::now();
        let mut model = SppModel::new();
        model.start(SppRun::test_rtk(1));
        let mut made = crate::live_spp::tests::solution(epoch_time(1.0), ecef(0.0, 0.0, 0.0));
        made.status = SolutionStatus::Dgps;
        let event = SessionEvent::Epoch {
            time: made.time,
            result: Ok(made),
        };
        let mut given = update(1, vec![event], now);
        given.run = SppRun::test_rtk(1);
        model.on_update(given);
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(view.state, "Solution: corrected");
        assert_eq!(view.mark, Some(SolutionKind::Corrected));
        assert_eq!(kind_name(SolutionKind::Corrected), "corrected");
        assert!(row(&view, "rtklib2").contains(", Q 4 corrected, ns 9, "));
    }

    // A ratio under the limit never shows as the limit, an age above it neither, and no
    // age shows as "-0.0".
    #[test]
    fn a_rounded_value_never_says_the_wrong_side_of_its_limit() {
        let mut made = crate::live_spp::tests::solution(epoch_time(1.0), ecef(0.0, 0.0, 0.0));
        for (ratio, text) in [(2.96, "2.9"), (2.9999, "2.9"), (3.0, "3.0"), (3.19, "3.1")] {
            made.ratio = Some(ratio);
            assert_eq!(ratio_text(&made), format!("{text}, a fix needs 3.0"));
        }
        for (age, text) in [(30.0, "30.0"), (30.001, "30.1"), (31.4, "31.4")] {
            assert_eq!(age_text(age), text);
        }
        assert_eq!(
            no_solution_text(&Error::AgeOfDifferential { age: 30.04 }),
            "No solution: the base data are 30.1 s old, the limit is 30 s. See the view \
             Corrections."
        );
        for (age, text) in [(-0.001, "0.0"), (-0.04, "0.0"), (-0.2, "-0.2")] {
            let base = BaseFacts {
                satellites: Some(9),
                age_s: Some(age),
                ..BaseFacts::default()
            };
            assert_eq!(
                base_text(base),
                Some(format!("data {text} s old, 9 satellites"))
            );
        }
    }

    // A receiver that uses corrections and says neither fix nor float.
    #[test]
    fn the_row_of_the_receiver_says_with_corrections() {
        let now = Instant::now();
        let mut model = started();
        let mut fix = pvt(1_000_000, true, Some(0.0));
        fix.fix_type = FixType::Fix3D;
        fix.diff_soln = true;
        model.observe_fix(&live(fix, now));
        model.on_update(with_store(vec![solved(1000.0, ecef(1e-5, 0.0, 10.0))], now));
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(
            row(&view, "receiver"),
            "lat 0.0000000 deg, lon 0.0000000 deg, height 10.000 m, 3D fix, with corrections, \
             dt 0.0 ms"
        );
    }

    // No state text holds the `Debug` form of an error.
    #[test]
    fn no_text_holds_the_debug_form_of_an_error() {
        let now = Instant::now();
        let mut model = started();
        for (n, error) in [
            Error::TooFewSatellites { used: 3 },
            Error::BadGeometry { gdop: None },
            Error::SingularMatrix,
        ]
        .into_iter()
        .enumerate()
        {
            model.on_update(with_store(vec![failed(1.0 + n as f64, error)], now));
            let view = spp_view(&model, &boxes(true), true, now);
            let all = format!("{} {:?}", view.state, view.rows);
            for debug in ["TooFewSatellites", "BadGeometry", "SingularMatrix"] {
                assert!(!all.contains(debug), "{all}");
            }
        }
    }

    #[test]
    fn terminal_text_names_the_reason_and_restart_and_hides_current_values() {
        use rtklib2_stream::session::SessionEvent;
        let now = Instant::now();
        let satellite = "G01".parse().unwrap();
        for (error, reason) in [
            (
                LiveNavigationError::MissingHistory { satellite },
                "epoch needs discarded navigation history",
            ),
            (
                LiveNavigationError::HistoryFull { satellite },
                "live navigation history is full",
            ),
            (LiveNavigationError::InvalidTime, "invalid observation time"),
            (
                LiveNavigationError::InvalidRecord { satellite },
                "invalid navigation record",
            ),
            (
                LiveNavigationError::InvalidKlobuchar,
                "invalid Klobuchar values",
            ),
        ] {
            let mut model = started();
            model.on_update(with_store(vec![solved(1.0, ecef(0.0, 0.0, 0.0))], now));
            model.on_update(with_store(vec![SessionEvent::Stopped { error }], now));
            let view = spp_view(&model, &boxes(true), true, now);
            assert_eq!(
                view.state,
                format!("Calculation stopped: {reason}. {RESTART_TEXT}")
            );
            assert!(view.rows.is_empty());
            assert!(!view.plot);
            assert!(!view.grey);
            assert!(!view.state.contains("G01"));
            assert!(!view.state.contains(&format!("{error:?}")));
            assert_eq!(spp_view(&model, &boxes(false), true, now).state, OFF_TEXT);
        }
    }

    // Nothing more comes from a recording: its view waits for no data and asks for no
    // new start.
    #[test]
    fn the_view_of_a_recording_waits_for_nothing() {
        let now = Instant::now();
        let mut model = started();
        let error = Error::TooFewSatellites { used: 0 };
        model.on_update(update(1, vec![failed(1.0, error)], now));
        let view = recorded_view(&model, &boxes(true), true, now);
        assert_eq!(view.state, NO_ORBITS_TEXT);
        assert!(!view.state.contains("Waiting"));
        let mut model = started();
        let error = LiveNavigationError::InvalidTime;
        model.on_update(with_store(
            vec![rtklib2_stream::session::SessionEvent::Stopped { error }],
            now,
        ));
        let view = recorded_view(&model, &boxes(true), true, now);
        assert_eq!(view.state, "Calculation stopped: invalid observation time.");
        // A moment before the first epoch gives no advice on how to record.
        let none = started();
        let state = |later| recorded_view(&none, &boxes(true), later, now).state;
        assert_eq!(state(false), NO_RAW_TEXT);
        assert_eq!(state(true), NO_EPOCH_YET_TEXT);
    }

    // The options text and the row 1 texts.
    #[test]
    fn the_options_the_store_and_the_klobuchar_texts() {
        let now = Instant::now();
        let mut model = started();
        let view = spp_view(&model, &boxes(true), true, now);
        // The five systems of `-sys G,R,E,J,C`, in the order of `System`.
        assert_eq!(
            view.options,
            "GPS, GLONASS, Galileo, QZSS, BeiDou, elevation mask 15 deg, RAIM off, weight by \
             elevation"
        );
        assert_eq!(view.ephemerides.as_deref(), Some("ephemerides: none"));
        assert_eq!(view.klobuchar.as_deref(), Some("Klobuchar: no"));
        model.on_update(with_store(vec![failed(1.0, Error::NoObservations)], now));
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(
            view.ephemerides.as_deref(),
            Some("ephemerides: GPS 9, Galileo 4")
        );
        assert_eq!(view.klobuchar.as_deref(), Some("Klobuchar: yes"));
        // A store with every listed system (made-up counts).
        let mut all = update(1, vec![failed(2.0, Error::NoObservations)], now);
        all.store = StoreSummary {
            systems: vec![
                (System::Gps, 9),
                (System::Glonass, 7),
                (System::Galileo, 4),
                (System::Qzss, 2),
                (System::BeiDou, 11),
            ],
            klobuchar: false,
        };
        model.on_update(all);
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(
            view.ephemerides.as_deref(),
            Some("ephemerides: GPS 9, GLONASS 7, Galileo 4, QZSS 2, BeiDou 11")
        );
        assert_eq!(view.klobuchar.as_deref(), Some("Klobuchar: no"));
        // Off: only the options and the state text.
        let off = spp_view(&model, &boxes(false), true, now);
        assert_eq!(off.ephemerides, None);
        assert_eq!(off.klobuchar, None);
        assert!(off.rows.is_empty());
        assert!(!off.plot);
    }

    // The options text names the weight of the run whose values are shown, and without
    // one the weight of the box: with the switch off, on without a port, waiting, with a
    // solution, after a disconnect and after a stop of the calculation.
    #[test]
    fn the_options_text_names_the_active_weight() {
        use rtklib2_stream::session::SessionEvent;
        let now = Instant::now();
        let plain = "weight by elevation";
        let strength = "weight by elevation and signal strength (0.01 m at 52 dB-Hz)";
        let ends = |spp: &SppModel, on, weighted, connected, text: &str| {
            let view = spp_view(spp, &weighted_boxes(on, weighted), connected, now);
            let end = format!("RAIM off, {text}");
            assert!(view.options.ends_with(&end), "{}", view.options);
        };
        for (weighted, text) in [(false, plain), (true, strength)] {
            let idle = SppModel::new();
            ends(&idle, false, weighted, true, text);
            ends(&idle, true, weighted, false, text);
            let mut model = SppModel::new();
            model.start(SppRun::test_with(1, weighted));
            // The box no longer says what the run does: the run counts.
            ends(&model, true, !weighted, true, text);
            let mut solution = update(1, vec![solved(1.0, ecef(0.0, 0.0, 0.0))], now);
            solution.run = SppRun::test_with(1, weighted);
            model.on_update(solution);
            ends(&model, true, !weighted, true, text);
            ends(&model, true, !weighted, false, text);
            let error = LiveNavigationError::InvalidTime;
            let mut stop = update(1, vec![SessionEvent::Stopped { error }], now);
            stop.run = SppRun::test_with(1, weighted);
            model.on_update(stop);
            assert!(model.stopped().is_some(), "premise");
            ends(&model, true, !weighted, true, text);
        }
        let text = weight_hover_text();
        for part in ["stats-errsnr = 0.01 m", "Sends nothing to the receiver"] {
            assert!(text.contains(part), "{text}");
        }
    }

    /// The row with this name.
    fn row<'a>(view: &'a SppView, name: &str) -> &'a str {
        &view
            .rows
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("no row {name}"))
            .1
    }

    // The rows of a solution with a pair. The receiver is at latitude 0 and longitude 0
    // at 10 m, the solution 1e-5 deg north of it at 10 m: north 1.1057 m (1.1057428 m
    // of the test `difference_of_a_point_north_at_the_equator` of `compare.rs`, plus
    // 1.7e-6 m for the height), east 0, up about -1e-7 m, which shows as 0.000 and not
    // as -0.000.
    #[test]
    fn the_rows_of_a_solution_with_a_pair() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(1_000_000, true, Some(0.0)), now));
        model.on_update(with_store(vec![solved(1000.0, ecef(1e-5, 0.0, 10.0))], now));
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(view.state, "Solution");
        assert!(view.plot);
        assert!(!view.grey);
        assert_eq!(row(&view, "Epoch"), "GPS week 1024, 1000.000 s");
        assert_eq!(
            row(&view, "rtklib2"),
            "lat 0.0000100 deg, lon 0.0000000 deg, height 10.000 m, Q 5 single, ns 9, \
             sd E 0.900 N 1.200 U 2.800 m"
        );
        let names: Vec<&str> = view.rows.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            [
                "Epoch",
                "rtklib2",
                "other systems",
                "receiver",
                "difference",
                "epochs",
                "library"
            ]
        );
        assert_eq!(row(&view, "other systems"), "none");
        assert_eq!(
            row(&view, "receiver"),
            "lat 0.0000000 deg, lon 0.0000000 deg, height 10.000 m, no fix, dt 0.0 ms"
        );
        assert_eq!(
            row(&view, "difference"),
            "E 0.000 m N 1.106 m U 0.000 m H 1.106 m 3D 1.106 m"
        );
        assert_eq!(
            row(&view, "epochs"),
            "1 with a solution, 0 without, 1 paired"
        );
        assert_eq!(
            row(&view, "library"),
            "bad messages 0, RXM-RAWX without an epoch 0, dropped subframes 0"
        );
    }

    // The row "other systems" names the systems of `time_offsets` in the order of
    // `System`, not in the order of the solution (GLONASS, Galileo, BeiDou, QZSS is the
    // order of RTKLIB-EX); an empty list gives "none".
    #[test]
    fn the_other_systems_row_names_the_used_systems_in_the_order_of_the_list() {
        let now = Instant::now();
        let mut model = started();
        let order = [
            System::Glonass,
            System::Galileo,
            System::BeiDou,
            System::Qzss,
        ];
        model.on_update(with_store(
            vec![solved_with_offsets(1.0, ecef(0.0, 0.0, 0.0), &order)],
            now,
        ));
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(
            row(&view, "other systems"),
            "GLONASS, Galileo, QZSS, BeiDou"
        );
        model.on_update(with_store(vec![solved(2.0, ecef(0.0, 0.0, 0.0))], now));
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(row(&view, "other systems"), "none");
    }

    // No fix within the gap: the no-pair text with the gap of 12.5 ms, an empty
    // difference row.
    #[test]
    fn a_solution_without_a_pair_says_why() {
        let now = Instant::now();
        let mut model = started();
        model.on_update(with_store(vec![solved(1000.0, ecef(1e-5, 0.0, 10.0))], now));
        let view = spp_view(&model, &boxes(true), true, now);
        assert_eq!(
            row(&view, "receiver"),
            "No NAV-PVT with gnssFixOK within 12.5 ms of this epoch"
        );
        assert_eq!(row(&view, "difference"), "");
        assert_eq!(
            row(&view, "epochs"),
            "1 with a solution, 0 without, 0 paired"
        );
    }

    // An error epoch has the rows of the epoch and the counts only.
    #[test]
    fn an_error_epoch_has_no_solution_rows() {
        let now = Instant::now();
        let mut model = started();
        model.on_update(with_store(
            vec![failed(1000.0, Error::TooFewSatellites { used: 3 })],
            now,
        ));
        let view = spp_view(&model, &boxes(true), true, now);
        let names: Vec<&str> = view.rows.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["Epoch", "epochs", "library"]);
        assert_eq!(
            row(&view, "epochs"),
            "0 with a solution, 1 without, 0 paired"
        );
    }

    // The values are grey after the stale limit (3 s), not before.
    #[test]
    fn the_values_turn_grey_after_the_stale_limit() {
        let base = Instant::now();
        let mut model = started();
        model.on_update(with_store(vec![solved(1000.0, ecef(0.0, 0.0, 0.0))], base));
        let at = |ms: u64| base + Duration::from_millis(ms);
        assert!(!spp_view(&model, &boxes(true), true, at(3000)).grey);
        assert!(spp_view(&model, &boxes(true), true, at(3001)).grey);
    }

    #[test]
    fn the_hover_text_names_the_messages_and_the_ram_rule() {
        let text = hover_text();
        for part in [
            "NAV-PVT",
            "RXM-RAWX",
            "RXM-SFRBX",
            "in RAM",
            "does not turn them off",
        ] {
            assert!(text.contains(part), "{text}");
        }
    }
}
