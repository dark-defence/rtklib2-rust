//! The window that asks what RINEX files to make from a recording, shows the progress
//! and shows the result. The work is in [`crate::rinex`], and so are the texts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use rtklib2_stream::rinex_files::RinexFile;

use crate::job::{Job, Polled, Progress};
use crate::rinex::{self, Choices, Count, Failure, Made, Plan, Version, text};

/// The width of the window in points.
const WIDTH: f32 = 480.0;

/// The width of the column of the file names.
const NAME_WIDTH: f32 = 260.0;

/// The width of the column of the record counts.
const COUNT_WIDTH: f32 = 60.0;

/// The rows of a list that show without scrolling.
const ROWS: f32 = 6.0;

/// How often the bar is drawn again while the files are made.
const REPAINT_PERIOD: Duration = Duration::from_millis(100);

/// The longest wait for the work at the end of the program. One read is 64 KiB
/// (`untested` start value).
const STOP_LIMIT: Duration = Duration::from_secs(2);

/// What the thread does.
type Work = Arc<dyn Fn(&Plan, &Progress) -> Result<Made, Failure> + Send + Sync>;

/// What the window shows.
enum State {
    Choose {
        plan: Plan,
        /// The last run was cancelled.
        cancelled: bool,
    },
    Run {
        plan: Plan,
        job: Job<Result<Made, Failure>>,
    },
    Done {
        name: String,
        made: Made,
    },
    Failed {
        name: String,
        message: String,
    },
}

/// What a click asks for.
enum Click {
    Choose(Choices),
    Make,
    Cancel,
    Again,
    Close,
}

/// The window. The choices are kept while the program runs.
pub(crate) struct RinexWindow {
    choices: Choices,
    /// The recording that the window is about.
    path: PathBuf,
    /// `None`: the window is closed.
    state: Option<State>,
    work: Work,
}

impl Default for RinexWindow {
    fn default() -> RinexWindow {
        RinexWindow {
            choices: Choices::default(),
            path: PathBuf::new(),
            state: None,
            work: Arc::new(rinex::run),
        }
    }
}

/// The state that asks for the choices for the recording at `path`.
fn choose(path: &Path, choices: Choices) -> State {
    match rinex::plan(path, choices) {
        Ok(plan) => State::Choose {
            plan,
            cancelled: false,
        },
        Err(failure) => {
            let name = path.file_name().unwrap_or_default();
            failed(name.to_string_lossy().into_owned(), failure)
        }
    }
}

fn failed(name: String, failure: Failure) -> State {
    let message = match failure {
        Failure::Cancelled => text::CANCELLED.to_owned(),
        Failure::Message(message) => message,
    };
    State::Failed { name, message }
}

fn draw_from(ui: &mut egui::Ui, name: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(text::FROM).weak());
        ui.add(egui::Label::new(name).wrap());
    });
}

/// A label that holds its column; a name that is too long is cut and shows on hover.
fn column(ui: &mut egui::Ui, width: f32, align: egui::Layout, label: impl Into<egui::WidgetText>) {
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, align, |ui| {
        ui.set_min_width(width);
        ui.add(egui::Label::new(label).truncate());
    });
}

/// A list of files that scrolls after [`ROWS`] rows.
fn list(ui: &mut egui::Ui, rows: impl FnOnce(&mut egui::Ui)) {
    let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    egui::ScrollArea::vertical()
        .max_height(ROWS * row - ui.spacing().item_spacing.y)
        .auto_shrink([false, true])
        .show(ui, rows);
}

fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(label).selected(true)
}

fn draw_choose(ui: &mut egui::Ui, plan: &Plan, cancelled: bool) -> Option<Click> {
    let mut choices = plan.choices();
    draw_from(ui, plan.name());
    if cancelled {
        ui.label(text::CANCELLED);
    }
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(text::VERSION).weak());
        ui.selectable_value(&mut choices.version, Version::V304, text::VERSION_304);
        ui.selectable_value(&mut choices.version, Version::V211, text::VERSION_211);
    });
    ui.horizontal(|ui| {
        ui.checkbox(&mut choices.strength, text::STRENGTH)
            .on_hover_text(text::STRENGTH_HOVER);
        ui.checkbox(&mut choices.doppler, text::DOPPLER);
    });
    ui.separator();
    ui.label(egui::RichText::new(text::FILES_HEADING).weak());
    let separate = plan.choices().version == Version::V211;
    list(ui, |ui| {
        for (file, name, existing) in plan.files() {
            ui.horizontal(|ui| {
                let left = egui::Layout::left_to_right(egui::Align::Center);
                column(ui, NAME_WIDTH, left, name);
                let note = if existing {
                    egui::RichText::new(text::REPLACED).color(ui.visuals().warn_fg_color)
                } else {
                    egui::RichText::new(text::holds(file, separate)).weak()
                };
                ui.label(note);
            });
        }
    });
    ui.label(egui::RichText::new(text::NOTE).small());
    let mut click = (choices != plan.choices()).then_some(Click::Choose(choices));
    ui.horizontal(|ui| {
        let replaced = plan.replaced();
        let make = match replaced {
            0 => text::MAKE.to_owned(),
            _ => text::replace_and_make(replaced),
        };
        if ui.add(primary(&make)).clicked() {
            click = Some(Click::Make);
        }
        if ui.button(text::CLOSE).clicked() {
            click = Some(Click::Close);
        }
    });
    click
}

fn draw_run(ui: &mut egui::Ui, name: &str, progress: &Progress) -> Option<Click> {
    draw_from(ui, name);
    let (done, total) = (progress.done(), progress.total().max(1));
    let percent = done.saturating_mul(100) / total;
    ui.add(egui::ProgressBar::new(percent as f32 / 100.0).text(format!("{percent}%")));
    ui.label(egui::RichText::new(text::WORKING).weak());
    let cancel = egui::Button::new(text::CANCEL);
    ui.add_enabled(!progress.is_cancelled(), cancel)
        .clicked()
        .then_some(Click::Cancel)
}

/// The count of a row and the word behind it.
fn count_texts(file: RinexFile, count: Count) -> (String, &'static str) {
    match count {
        Count::Records(records) => {
            let word = match file {
                RinexFile::Observation => text::EPOCHS,
                RinexFile::Navigation(_) => text::NAV_RECORDS,
                RinexFile::SbasLog => text::SBAS_MESSAGES,
            };
            (records.to_string(), word)
        }
        Count::NoData => (String::new(), text::NOT_MADE),
        Count::OldStays => (String::new(), text::OLD_STAYS),
    }
}

/// The lines about part files that stay.
fn draw_left(ui: &mut egui::Ui, left: &[String]) {
    for part in left {
        ui.colored_label(ui.visuals().warn_fg_color, text::not_removed(part));
    }
}

fn draw_done(ui: &mut egui::Ui, name: &str, made: &Made) -> Option<Click> {
    draw_from(ui, name);
    list(ui, |ui| {
        for row in &made.rows {
            let (count, word) = count_texts(row.file, row.count);
            ui.horizontal(|ui| {
                let left = egui::Layout::left_to_right(egui::Align::Center);
                let right = egui::Layout::right_to_left(egui::Align::Center);
                column(ui, NAME_WIDTH, left, row.name.as_str());
                column(ui, COUNT_WIDTH, right, count);
                ui.label(word);
            });
        }
    });
    if made.time_marks > 0 {
        ui.label(text::time_marks(made.time_marks));
    }
    if let Some((first, last)) = made.span {
        ui.label(text::span(first, last));
    }
    ui.label(egui::RichText::new(text::IN_FOLDER).small());
    draw_left(ui, &made.left);
    ui.button(text::CLOSE).clicked().then_some(Click::Close)
}

fn draw_failed(ui: &mut egui::Ui, name: &str, message: &str) -> Option<Click> {
    draw_from(ui, name);
    ui.add(egui::Label::new(message).wrap());
    let mut click = None;
    ui.horizontal(|ui| {
        if ui.add(primary(text::TRY_AGAIN)).clicked() {
            click = Some(Click::Again);
        }
        if ui.button(text::CLOSE).clicked() {
            click = Some(Click::Close);
        }
    });
    click
}
