//! The window that asks what RINEX files to make from a recording, shows the progress
//! and shows the result. The work is in [`crate::rinex`], and so are the texts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use rtklib2_stream::rinex_files::RinexFile;

use crate::job::{Job, Polled, Progress};
use crate::open::REPAINT_PERIOD;
use crate::rinex::{self, Choices, Count, Failure, Made, Plan, Version, text};
use crate::solution_file::grouped;

/// The width of the window in points.
const WIDTH: f32 = 480.0;

/// The width of the column of the file names.
const NAME_WIDTH: f32 = 260.0;

/// The width of the column of the record counts.
const COUNT_WIDTH: f32 = 60.0;

/// The rows of a list that show without scrolling.
const ROWS: f32 = 6.0;

/// What stands for the letters that are cut from the middle of a name.
const CUT: &str = "...";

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

impl RinexWindow {
    /// `Some` while files are being made: then no other recording can be taken, and
    /// this is the hover of the grey buttons that open this window.
    pub(crate) fn busy(&self) -> Option<&'static str> {
        matches!(self.state, Some(State::Run { .. })).then_some(text::BUSY)
    }

    /// Takes the window to the recording at `path`. It does nothing while files are
    /// being made.
    pub(crate) fn open(&mut self, path: &Path) {
        if self.busy().is_none() {
            path.clone_into(&mut self.path);
            self.state = Some(choose(path, self.choices));
        }
    }

    /// Stops the work and waits for it, so that no part file stays. The drop of the
    /// window calls it.
    fn stop(&mut self) {
        if let Some(State::Run { job, .. }) = &mut self.state {
            job.stop(STOP_LIMIT);
        }
    }

    /// Takes the result of the thread when it is there.
    pub(crate) fn poll(&mut self) {
        let Some(State::Run { plan, job }) = &mut self.state else {
            return;
        };
        let name = plan.name().to_owned();
        self.state = Some(match job.poll() {
            Polled::Running => return,
            Polled::Done(Ok(made)) => State::Done { name, made },
            Polled::Done(Err(Failure::Cancelled)) => State::Choose {
                plan: plan.clone(),
                cancelled: true,
            },
            Polled::Done(Err(failure)) => failed(name, failure),
            Polled::Failed => State::Failed {
                name,
                message: format!("{} {}", text::STOPPED, text::UNCHANGED),
            },
        });
    }

    /// Draws the window when it is open, and gives its rectangle.
    pub(crate) fn show(&mut self, ctx: &egui::Context) -> Option<egui::Rect> {
        self.poll();
        let state = self.state.as_ref()?;
        let mut open = true;
        let mut click = None;
        let mut window = egui::Window::new(text::TITLE)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center());
        // No cross while files are made: there is the button that cancels.
        if !matches!(state, State::Run { .. }) {
            window = window.open(&mut open);
        }
        let response = window.show(ctx, |ui| {
            ui.set_width(WIDTH);
            click = match state {
                State::Choose { plan, cancelled } => draw_choose(ui, plan, *cancelled),
                State::Run { plan, job } => draw_run(ui, plan.name(), job.progress()),
                State::Done { name, made } => draw_done(ui, name, made),
                State::Failed { name, message } => draw_failed(ui, name, message),
            };
        });
        if matches!(state, State::Run { .. }) {
            ctx.request_repaint_after(REPAINT_PERIOD);
        }
        if !open {
            click = Some(Click::Close);
        }
        if let Some(click) = click {
            self.act(ctx, click);
        }
        response.map(|response| response.response.rect)
    }

    fn act(&mut self, ctx: &egui::Context, click: Click) {
        match click {
            Click::Choose(choices) => {
                let version = self.choices.version != choices.version;
                self.choices = choices;
                // The names, and which of them are there, follow the version only.
                if version {
                    self.state = Some(choose(&self.path, choices));
                } else if let Some(State::Choose { plan, .. }) = &mut self.state {
                    plan.set_choices(choices);
                }
            }
            Click::Make => {
                if let Some(State::Choose { plan, .. }) = &self.state {
                    let plan = plan.clone();
                    let work = Arc::clone(&self.work);
                    let owned = plan.clone();
                    let wake = ctx.clone();
                    let job = Job::start(
                        "make-rinex",
                        move |progress| work(&owned, progress),
                        move || wake.request_repaint(),
                    );
                    self.state = Some(State::Run { plan, job });
                }
            }
            Click::Cancel => {
                if let Some(State::Run { job, .. }) = &self.state {
                    job.progress().cancel();
                }
            }
            Click::Again => self.state = Some(choose(&self.path, self.choices)),
            Click::Close => self.state = None,
        }
    }
}

/// At the end of the program: see [`RinexWindow::stop`].
impl Drop for RinexWindow {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The longest form of `name` that is at most `width` points wide, with [`CUT`] in its
/// middle, so that its start and its ending are seen. `None` when the whole name fits.
fn middle_cut(ui: &egui::Ui, name: &str, width: f32) -> Option<String> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let fits = |text: &str| {
        let color = egui::Color32::PLACEHOLDER;
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font.clone(), color);
        galley.size().x <= width
    };
    if fits(name) {
        return None;
    }
    let letters: Vec<char> = name.chars().collect();
    let cut = |kept: usize| {
        let tail = kept.div_ceil(2);
        let head: String = letters[..kept - tail].iter().collect();
        let tail: String = letters[letters.len() - tail..].iter().collect();
        format!("{head}{CUT}{tail}")
    };
    // The most letters that fit, by halving.
    let (mut low, mut high) = (0, letters.len() - 1);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(&cut(middle)) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    Some(cut(low))
}

/// The button that opens this window at a recording; true when it was clicked. With
/// `busy` it is grey and says why on hover.
pub(crate) fn make_rinex_button(ui: &mut egui::Ui, busy: Option<&'static str>) -> bool {
    let button = ui.add_enabled(busy.is_none(), egui::Button::new(text::BUTTON));
    match busy {
        Some(why) => button.on_disabled_hover_text(why),
        None => button,
    }
    .clicked()
}

/// A file name in one line of at most `width` points; a cut one shows whole on hover.
fn name_label(ui: &mut egui::Ui, name: &str, width: f32) {
    match middle_cut(ui, name, width) {
        Some(cut) => {
            ui.add(egui::Label::new(cut).extend()).on_hover_text(name);
        }
        None => {
            ui.add(egui::Label::new(name).extend());
        }
    }
}

fn draw_from(ui: &mut egui::Ui, name: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(text::FROM).weak());
        name_label(ui, name, ui.available_width());
    });
}

/// A column of a row of the list, so that the next one starts at the same place.
fn column(ui: &mut egui::Ui, width: f32, layout: egui::Layout, add: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_width(width);
        add(ui);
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
                column(ui, NAME_WIDTH, left, |ui| name_label(ui, name, NAME_WIDTH));
                let note = if existing {
                    egui::RichText::new(text::REPLACED).color(ui.visuals().warn_fg_color)
                } else {
                    egui::RichText::new(text::holds(file, separate)).weak()
                };
                ui.label(note);
            });
        }
    });
    ui.label(egui::RichText::new(text::NOTE).weak());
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
            (grouped(records), word)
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
                column(ui, NAME_WIDTH, left, |ui| {
                    name_label(ui, &row.name, NAME_WIDTH)
                });
                column(ui, COUNT_WIDTH, right, |ui| {
                    ui.label(count);
                });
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
    ui.label(egui::RichText::new(text::IN_FOLDER).weak());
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

#[cfg(all(test, debug_assertions))]
impl RinexWindow {
    /// A window whose thread does `work` in place of making files.
    pub(crate) fn with_work(
        work: impl Fn(&Plan, &Progress) -> Result<Made, Failure> + Send + Sync + 'static,
    ) -> RinexWindow {
        let mut window = RinexWindow::default();
        window.work = Arc::new(work);
        window
    }
}

// The drawing tests take the lock of the context of egui; see the module of the drawing
// tests of the application for why they need debug assertions.
#[cfg(all(test, debug_assertions))]
mod tests;
