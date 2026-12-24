//! What the positions of the view Plots are relative to: the list, the typed place, and
//! the work in a thread that takes each file about that origin and counts its numbers.
//! A typed place is only drawn: it goes into no status, log, file or `Debug`.

use crate::panels::keep_together;
use std::sync::Arc;

use eframe::egui;
use rtklib2_core::coord::Geodetic;

use super::{PlotFile, Tab};
use crate::compare::{Summary, rank_value, summary};
use crate::job::{Job, Polled, Progress};
use crate::series::Series;
use crate::series::origin::{
    About, Input, Missing, NoUp, Origin, Source, TypedPlace, about, mean_place,
};
use crate::solution_file::{Heights, LocalPoint, Places};
use crate::track::SolutionKind;

#[cfg(test)]
mod tests;

/// The share of the distances from the origin, of 1,000, that the ground plot shows at
/// the start (start value, `untested`).
const SHOWN_PER_MILLE: usize = 995;

const NO_BASE_TEXT: &str = "The file names no base station.";
const FRAMES_TEXT: &str = "The program does not change reference frames.";
const UNTYPED_TEXT: &str = "Type a latitude, a longitude and a height.";
const FAILED_TEXT: &str = "The numbers were not computed: an error in the program.";
const COMPUTING_TEXT: &str = "computing";

/// The entries of the list "Relative to".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Relative {
    #[default]
    EachMean,
    ReferenceMean,
    FirstPoint,
    LastPoint,
    Line,
    BaseStation,
    Typed,
}

const CHOICES: [(Relative, &str); 7] = [
    (Relative::EachMean, "mean of each file"),
    (Relative::ReferenceMean, "mean of reference file"),
    (Relative::FirstPoint, "first point of reference file"),
    (Relative::LastPoint, "last point of reference file"),
    (Relative::Line, "straight line of reference file"),
    (Relative::BaseStation, "base station of reference file"),
    (Relative::Typed, "typed point"),
];

/// How the points are coloured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Shade {
    #[default]
    ByFile,
    ByType,
}

const SHADES: [(Shade, &str); 2] = [
    (Shade::ByFile, "by file"),
    (Shade::ByType, "by solution type"),
];

/// The fields of a typed place: name, smallest and largest value.
const FIELDS: [(&str, f64, f64); 3] = [
    ("Latitude (deg)", -90.0, 90.0),
    ("Longitude (deg)", -180.0, 180.0),
    ("Height, ellipsoid (m)", -10_000.0, 100_000.0),
];

/// Decimals of the fields that the program fills: about a millimetre on the ground.
const PLACE_DECIMALS: [usize; 3] = [8, 8, 3];

/// The number in `text`, when it is one in the range of field `field`.
fn parsed(text: &str, field: usize) -> Option<f64> {
    let (_, low, high) = FIELDS[field];
    let value: f64 = text.trim().parse().ok()?;
    (low..=high).contains(&value).then_some(value)
}

/// One file as the work gets it.
pub(crate) struct Request {
    pub(crate) number: u64,
    pub(crate) name: String,
    pub(crate) input: Input,
}

/// The values of one file about the origin.
pub(crate) enum Values {
    /// Those of the file itself, about its own mean.
    Own,
    Offsets([Vec<f64>; 3]),
    Nothing,
}

/// What the table says of one file.
#[derive(Clone, Copy)]
pub(crate) struct Numbers {
    pub(crate) epochs: usize,
    /// The share of epochs with a fixed solution, in percent.
    pub(crate) fix_percent: f64,
    /// `None`: the file has no values about the origin.
    pub(crate) summary: Option<Summary>,
}

/// Why a file lacks something.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Note {
    NoUp(NoUp),
    Missing(Missing),
}

pub(crate) struct Entry {
    pub(crate) number: u64,
    pub(crate) values: Values,
    pub(crate) note: Option<Note>,
    pub(crate) numbers: Numbers,
}

/// What the work was made for.
#[derive(Clone, PartialEq)]
pub(crate) struct Key {
    pub(crate) numbers: Vec<u64>,
    /// The number of the reference file.
    pub(crate) reference: u64,
    pub(crate) origin: Origin,
}

pub(crate) struct Outcome {
    pub(crate) files: Vec<Entry>,
    /// The name of the reference file. It stands in the texts of this result also after
    /// the file is removed, until the next result is there.
    pub(crate) reference_name: String,
    /// The mean place of the reference file.
    pub(crate) reference_mean: Option<(Geodetic, Heights)>,
    /// Half of the width of the ground plot (m): at the start, and for all points.
    pub(crate) extent: [f64; 2],
}

fn fix_count(source: &Source) -> (usize, usize) {
    match source {
        Source::Earth { points, .. } => (points.len(), points.count(SolutionKind::Fix)),
        Source::FromBase(points) => {
            let fix = points.iter().filter(|p| p.kind == SolutionKind::Fix);
            (points.len(), fix.count())
        }
    }
}

/// Takes each file about `origin`; `reference` is the number of the reference file. It is
/// not complete when `progress` says to stop.
pub(crate) fn compute(
    files: &[Request],
    reference: u64,
    origin: Origin,
    progress: &Progress,
) -> Outcome {
    let of_reference = files.iter().find(|file| file.number == reference);
    let mut distances = Vec::new();
    let entries = files
        .iter()
        .map(|file| {
            let (epochs, fix) = fix_count(&file.input.source);
            let mut numbers = Numbers {
                epochs,
                fix_percent: 100.0 * fix as f64 / epochs.max(1) as f64,
                summary: None,
            };
            let reference_input = of_reference.map_or(&file.input, |r| &r.input);
            let same = file.number == reference;
            let (values, note) = match about(origin, &file.input, reference_input, same, progress) {
                About::Offsets { values, no_up } => {
                    let points: Vec<[f64; 3]> = (0..values[0].len())
                        .map(|i| [values[0][i], values[1][i], values[2][i]])
                        .collect();
                    numbers.summary = summary(&points);
                    distances.extend(points.iter().map(|p| p[0].hypot(p[1])));
                    let values = if origin == Origin::EachMean {
                        Values::Own
                    } else {
                        Values::Offsets(values)
                    };
                    (values, no_up.map(Note::NoUp))
                }
                About::Nothing(missing) => (Values::Nothing, Some(Note::Missing(missing))),
            };
            Entry {
                number: file.number,
                values,
                note,
                numbers,
            }
        })
        .collect();
    let extent = extent_of(&mut distances);
    Outcome {
        files: entries,
        reference_name: of_reference.map_or_else(String::new, |file| file.name.clone()),
        reference_mean: of_reference.and_then(|file| mean_place(&file.input)),
        extent,
    }
}

/// The distances (m) from the origin that the ground plot shows: at the start, and for
/// all points.
fn extent_of(distances: &mut [f64]) -> [f64; 2] {
    let farthest = distances.iter().copied().fold(0.0, f64::max);
    let most = rank_value(distances, SHOWN_PER_MILLE, 1_000).unwrap_or(0.0);
    [most, farthest]
}

/// [`extent_of`] the points with the offsets `east` and `north`.
pub(super) fn extent_of_offsets(east: &[f64], north: &[f64]) -> [f64; 2] {
    let offsets = east.iter().zip(north);
    extent_of(&mut offsets.map(|(e, n)| e.hypot(*n)).collect::<Vec<_>>())
}

/// The choices of the user and the last result of the work.
#[derive(Default)]
pub(crate) struct Position {
    pub(crate) relative: Relative,
    pub(crate) shade: Shade,
    /// The reference file that the user picked.
    pub(crate) reference: Option<u64>,
    /// The fields of the typed place.
    pub(crate) text: [String; 3],
    /// The last good place of the fields.
    point: Option<TypedPlace>,
    /// Whether the user wrote into a field.
    pub(crate) edited: bool,
    outcome: Option<(Key, Outcome)>,
    /// Counts the results, so that drawings of an old one are made again.
    version: u64,
    job: Option<(Key, Job<Outcome>)>,
    /// The key of the work that ended without a result.
    failed: Option<Key>,
    /// Copies of the vectors of the files that have no place, for the thread.
    copies: Vec<(u64, Arc<Vec<LocalPoint>>)>,
}

impl Position {
    /// The number of the reference file: the picked one while it is shown, else the first
    /// shown file.
    pub(crate) fn reference_of(&self, files: &[PlotFile<'_>]) -> u64 {
        let shown = |number| files.iter().any(|f| f.file.number() == number);
        self.reference
            .filter(|&number| shown(number))
            .or_else(|| files.first().map(|f| f.file.number()))
            .unwrap_or_default()
    }

    /// The result, when there is one.
    pub(crate) fn outcome(&self) -> Option<(&Key, &Outcome)> {
        self.outcome.as_ref().map(|(key, outcome)| (key, outcome))
    }

    /// The entry of the file `number` in the result.
    pub(crate) fn entry(&self, number: u64) -> Option<&Entry> {
        let (_, outcome) = self.outcome.as_ref()?;
        outcome.files.iter().find(|entry| entry.number == number)
    }

    pub(crate) fn computing(&self) -> bool {
        self.job.is_some()
    }

    /// East, north and up of the file `number` as they are drawn, with a number that
    /// changes when they do; `None` for nothing to draw. While the work goes on, the old
    /// values stay.
    pub(crate) fn values<'a>(
        &'a self,
        number: u64,
        series: &'a Series,
    ) -> Option<([&'a [f64]; 3], u64)> {
        let own = || Some(([&series.east[..], &series.north, &series.up], 0));
        match self.entry(number).map(|entry| &entry.values) {
            Some(Values::Own) => own(),
            Some(Values::Offsets([east, north, up])) => Some(([east, north, up], self.version)),
            Some(Values::Nothing) => None,
            None if self.relative == Relative::EachMean => own(),
            None => None,
        }
    }

    /// The origin that the choices give.
    fn origin(&self) -> Origin {
        match self.relative {
            Relative::EachMean => Origin::EachMean,
            Relative::ReferenceMean => Origin::ReferenceMean,
            Relative::FirstPoint => Origin::FirstPoint,
            Relative::LastPoint => Origin::LastPoint,
            Relative::Line => Origin::Line,
            Relative::BaseStation => Origin::BaseStation,
            Relative::Typed => Origin::Typed(self.point),
        }
    }

    /// Fills the fields with the mean of the reference file, so that nobody types from
    /// nothing, and takes the place of the fields when it is good. The field of the
    /// height is above the ellipsoid: it stays empty for a file with heights above
    /// the geoid.
    fn read_fields(&mut self, reference: u64) {
        let mean = self
            .outcome
            .as_ref()
            .filter(|(key, _)| key.reference == reference)
            .and_then(|(_, outcome)| outcome.reference_mean)
            .filter(|_| !self.edited);
        if let Some((mean, heights)) = mean {
            let values = [
                Some(mean.latitude_rad().to_degrees()),
                Some(mean.longitude_rad().to_degrees()),
                (heights == Heights::Ellipsoid).then_some(mean.height_m()),
            ];
            self.text = std::array::from_fn(|i| {
                values[i].map_or_else(String::new, |v| format!("{:.*}", PLACE_DECIMALS[i], v))
            });
        }
        let read: [Option<f64>; 3] = std::array::from_fn(|i| parsed(&self.text[i], i));
        let place = match read {
            [Some(latitude_deg), Some(longitude_deg), Some(height_m)] => Some(TypedPlace {
                latitude_deg,
                longitude_deg,
                height_m,
            }),
            _ => None,
        };
        // A field that the user writes into keeps the last good place; fields that the
        // program fills have no other place than their own.
        if place.is_some() || mean.is_some() {
            self.point = place;
        }
    }

    /// The vectors of a file with no place, copied once.
    fn copy_of(&mut self, number: u64, points: &[LocalPoint]) -> Arc<Vec<LocalPoint>> {
        if let Some((_, copy)) = self.copies.iter().find(|(of, _)| *of == number) {
            return Arc::clone(copy);
        }
        let copy = Arc::new(points.to_vec());
        self.copies.push((number, Arc::clone(&copy)));
        copy
    }

    fn requests(&mut self, files: &[PlotFile<'_>]) -> Vec<Request> {
        files
            .iter()
            .map(|plotted| {
                let (number, file) = (plotted.file.number(), plotted.file.file());
                let source = match &file.places {
                    Places::Earth { points, heights } => Source::Earth {
                        points: Arc::clone(points),
                        heights: *heights,
                    },
                    Places::FromBase(points) => Source::FromBase(self.copy_of(number, points)),
                };
                Request {
                    number,
                    name: plotted.file.name().to_owned(),
                    input: Input {
                        source,
                        base: file.base,
                    },
                }
            })
            .collect()
    }

    /// Takes the result of the work when it is there, and starts new work when the
    /// choices or the files are not those of the result.
    pub(crate) fn update(&mut self, ctx: &egui::Context, files: &[PlotFile<'_>]) {
        if let Some((key, job)) = &mut self.job {
            match job.poll() {
                Polled::Running => (),
                Polled::Done(outcome) => {
                    self.outcome = Some((key.clone(), outcome));
                    self.version += 1;
                    self.job = None;
                    self.failed = None;
                }
                Polled::Failed => {
                    self.failed = Some(key.clone());
                    self.job = None;
                }
            }
        }
        let reference = self.reference_of(files);
        self.read_fields(reference);
        let key = Key {
            numbers: files.iter().map(|f| f.file.number()).collect(),
            reference,
            origin: self.origin(),
        };
        self.copies
            .retain(|(number, _)| key.numbers.contains(number));
        let has = |other: Option<&Key>| other.is_some_and(|other| *other == key);
        if has(self.outcome.as_ref().map(|(of, _)| of)) || has(self.failed.as_ref()) {
            self.job = None;
        } else if !has(self.job.as_ref().map(|(of, _)| of)) {
            let requests = self.requests(files);
            let (origin, wake) = (key.origin, ctx.clone());
            let job = Job::start(
                "plot-numbers",
                move |progress| compute(&requests, reference, origin, progress),
                move || wake.request_repaint(),
            );
            self.job = Some((key, job));
        }
    }

    /// Forgets the files; the choices stay.
    pub(crate) fn clear(&mut self) {
        self.outcome = None;
        self.job = None;
        self.failed = None;
        self.copies.clear();
    }

    /// The tab, the lists and the fields of the typed place.
    pub(super) fn head(&mut self, ui: &mut egui::Ui, files: &[PlotFile<'_>], tab: &mut Tab) {
        let reference = self.reference_of(files);
        let named = files.iter().find(|f| f.file.number() == reference);
        // A file with vectors from a base station is about that station as it is.
        let no_base = named.is_some_and(|f| {
            let file = f.file.file();
            matches!(file.places, Places::Earth { .. }) && file.base.is_none()
        });
        ui.horizontal_wrapped(|ui| {
            super::tabs(ui, tab);
            let chosen = CHOICES.iter().find(|(of, _)| *of == self.relative);
            keep_together(ui, "relative", |ui| {
                let word = ui.label("Relative to");
                let list = egui::ComboBox::from_id_salt("plots_relative")
                    .selected_text(chosen.map_or("", |(_, text)| text))
                    .show_ui(ui, |ui| {
                        for (choice, text) in CHOICES {
                            let off = choice == Relative::BaseStation && no_base;
                            ui.add_enabled_ui(!off, |ui| {
                                ui.selectable_value(&mut self.relative, choice, text);
                            });
                            if off {
                                ui.weak(NO_BASE_TEXT);
                            }
                        }
                    });
                [word, list.response]
            });
            let shade = SHADES.iter().find(|(of, _)| *of == self.shade);
            keep_together(ui, "colour", |ui| {
                let word = ui.label("Colour");
                let list = egui::ComboBox::from_id_salt("plots_colour")
                    .selected_text(shade.map_or("", |(_, text)| text))
                    .show_ui(ui, |ui| {
                        for (shade, text) in SHADES {
                            ui.selectable_value(&mut self.shade, shade, text);
                        }
                    });
                [word, list.response]
            });
            let needs = !matches!(self.relative, Relative::EachMean | Relative::Typed);
            if needs && files.len() > 1 {
                keep_together(ui, "reference", |ui| {
                    let word = ui.label("Reference file");
                    let list = egui::ComboBox::from_id_salt("plots_reference")
                        .selected_text(named.map_or("", |f| f.file.name()))
                        .show_ui(ui, |ui| {
                            for plotted in files {
                                let number = plotted.file.number();
                                let picked = number == reference;
                                if ui.selectable_label(picked, plotted.file.name()).clicked() {
                                    self.reference = Some(number);
                                }
                            }
                        });
                    [word, list.response]
                });
            }
            if self.computing() {
                ui.weak(COMPUTING_TEXT);
            }
            if self.failed.is_some() {
                ui.label(FAILED_TEXT);
            }
        });
        if self.relative == Relative::Typed {
            self.typed_fields(ui);
        }
    }

    fn typed_fields(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, (name, _, _)) in FIELDS.iter().enumerate() {
                keep_together(ui, name, |ui| {
                    let word = ui.label(*name);
                    let bad = parsed(&self.text[i], i).is_none();
                    let field = ui.scope(|ui| {
                        if bad {
                            let visuals = ui.visuals_mut();
                            visuals.text_edit_bg_color =
                                Some(visuals.error_fg_color.gamma_multiply(0.3));
                        }
                        let field = egui::TextEdit::singleline(&mut self.text[i]);
                        ui.add(field.desired_width(100.0).id_salt(("plots_place", i)))
                    });
                    self.edited |= field.inner.changed();
                    [word, field.response]
                });
            }
        });
        for (i, (name, low, high)) in FIELDS.iter().enumerate() {
            if parsed(&self.text[i], i).is_none() {
                let error = ui.visuals().error_fg_color;
                ui.colored_label(error, format!("{name}: a number from {low} to {high}."));
            }
        }
        ui.label(FRAMES_TEXT);
    }

    /// Says what the values on screen are relative to.
    pub(crate) fn origin_text(&self, files: &[PlotFile<'_>]) -> String {
        let (origin, name) = match &self.outcome {
            Some((key, outcome)) => (key.origin, outcome.reference_name.as_str()),
            None => (self.origin(), name_of(files, self.reference_of(files))),
        };
        let of = |what: &str| format!("Relative to the {what} of {name}.");
        match origin {
            Origin::EachMean => "Relative to the mean of each file.".to_owned(),
            Origin::ReferenceMean => format!("Relative to the mean of {name}."),
            Origin::FirstPoint => of("first point"),
            Origin::LastPoint => of("last point"),
            Origin::Line => of("straight line"),
            Origin::BaseStation => of("base station"),
            Origin::Typed(_) => "Relative to the typed point.".to_owned(),
        }
    }

    /// One line for each thing that a shown file lacks.
    pub(crate) fn notes(&self, files: &[PlotFile<'_>]) -> Vec<String> {
        let Some((_, outcome)) = &self.outcome else {
            return Vec::new();
        };
        let reference = outcome.reference_name.as_str();
        let unplaced =
            |name| format!("{name}: the file names no base station, so its place is not known.");
        let mut lines: Vec<String> = Vec::new();
        let mut add = |line: String| {
            if !lines.contains(&line) {
                lines.push(line);
            }
        };
        for plotted in files {
            let name = plotted.file.name();
            match self.entry(plotted.file.number()).and_then(|e| e.note) {
                None => (),
                Some(Note::NoUp(lost)) => {
                    let above = if lost == NoUp::File { name } else { reference };
                    add(format!(
                        "{above}: heights above the geoid, no Up here. East and north can \
                         move by up to 2 cm for each km from the reference."
                    ));
                }
                Some(Note::Missing(Missing::Unplaced {
                    file,
                    reference: of_reference,
                })) => {
                    if of_reference {
                        add(unplaced(reference));
                    }
                    if file {
                        add(unplaced(name));
                    }
                }
                Some(Note::Missing(Missing::NoBaseStation)) => {
                    add(format!("{reference}: the file names no base station."));
                }
                Some(Note::Missing(Missing::Untyped)) => add(UNTYPED_TEXT.to_owned()),
            }
        }
        lines
    }
}

/// The name of the shown file `number`; empty when it is not shown.
fn name_of<'a>(files: &[PlotFile<'a>], number: u64) -> &'a str {
    files
        .iter()
        .find(|plotted| plotted.file.number() == number)
        .map_or("", |plotted| plotted.file.name())
}
