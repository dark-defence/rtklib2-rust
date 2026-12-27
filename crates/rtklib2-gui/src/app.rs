//! The application state and the main window.
//!
//! `App::logic` drains the events of the I/O thread and updates the state; `App::ui`
//! draws from the state and sends commands. Neither of them blocks.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_formats::ubx::cfg::{KeyId, Layer};

use crate::against::{self, Against, With};
use crate::compare::Reference;
#[cfg(all(test, debug_assertions))]
use crate::config_model::ConfigModel;
use crate::cursor::{self, Epochs, FileEpochs, TimeCursor};
use crate::layers::{LayerAction, LayerList, Shown, Source, place_to_copy};
#[cfg(all(test, debug_assertions))]
use crate::live_spp::spp_outputs_request;
use crate::map::ground::Ground;
use crate::map::pictures::Pictures;
use crate::message::{LiveData, version_text};
#[cfg(test)]
pub(crate) use crate::model::Model;
#[cfg(all(test, debug_assertions))]
use crate::model::STATUS_NOT_CONNECTED;
use crate::open::{Added, Files};
use crate::panels::config::{self, ConfigButton};
use crate::panels::connection::{Action, ConnectionPanel, ConnectionView};
use crate::panels::corrections::{self, Ask};
use crate::panels::dashboard::{self, START_REFERENCE};
use crate::panels::known_point::{Change, KnownPanel};
use crate::panels::left::{self, Asked, LeftPanel};
use crate::panels::map::{
    Base, Chosen, Compared, GroundMap, MapView, MarkClick, Referred, Tracks, reference_of,
};
use crate::panels::plots::{PlotFile, PlotsView};
use crate::panels::receivers::{
    self, EntryAction, ReceiversPanel, copy_origin, go_to_origin, is_listed,
};
use crate::panels::rinex::RinexWindow;
use crate::panels::rtklib2::{Feed, SwitchChange};
use crate::panels::satellites::{SatelliteView, Sky, receiver_position};
use crate::panels::time_bar::{self, Bar, StripSource, TimeBar};
use crate::panels::{device, fix, messages, rtklib2, signals, sky, start, status_bar};
use crate::receivers::Receiver;
use crate::receivers::{FULL_TEXT, PortSystem, ReceiverId, Receivers};
use crate::replay::{Replay, Timeline};
use crate::satellites::past::SkyAt;
use crate::session::{
    Command, Event, GUI_MESSAGE_ITEMS, MessageSet, RAW_MESSAGE_ITEMS, ReadRequest, Request,
    SessionHandle, Tag, TagIssuer,
};
use crate::solution_file::Heights;
use crate::track::TrackOrigin;

/// How long the status bar says that a place was copied, in place of the status of the
/// selected receiver.
const NOTICE_TIME: Duration = Duration::from_secs(5);

/// Said in the view Configuration of a recording.
const RECORDING_CONFIG_TEXT: &str = "This is a recording. There is no receiver to configure.";
const RECORDING_CONFIG_HINT: &str = "Select a connected receiver, or connect one.";

/// Said on both switches: the program writes to RAM only and never turns off.
pub(crate) const OUTPUTS_STAY_TEXT: &str = "The receiver keeps these outputs until it restarts or loses power. The program does not turn them off.";

/// How often the window is painted again while a port is open, so that "since last"
/// moves also when no data comes.
const IDLE_REPAINT: Duration = Duration::from_millis(250);

/// The two switches of the left panel. Both start on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeviceOptions {
    /// Turn on the messages of the panels, in RAM, when the port is open.
    pub(crate) gui_messages: bool,
    /// Turn on RXM-RAWX and RXM-SFRBX, in RAM, when a recording starts.
    pub(crate) raw_measurements: bool,
}

impl Default for DeviceOptions {
    fn default() -> DeviceOptions {
        DeviceOptions {
            gui_messages: true,
            raw_measurements: true,
        }
    }
}

/// The keys of the read at connect: the eight message outputs that the program turns on.
/// The read keeps their RAM values from before the program changed them, for the preset
/// `MessagesBeforeConnect`.
pub(crate) fn connect_read_keys() -> Vec<KeyId> {
    GUI_MESSAGE_ITEMS
        .iter()
        .chain(RAW_MESSAGE_ITEMS.iter())
        .map(|info| info.id)
        .collect()
}

/// The requests that the program makes when the port opens. With the GUI messages on:
/// the read of the message outputs of RAM (a poll, it writes nothing), the VALSET of
/// the GUI messages (RAM only) and the version poll. With them off: the version poll.
/// None of them is a request of a user action.
pub(crate) fn startup_requests(options: DeviceOptions) -> Vec<Request> {
    if options.gui_messages {
        vec![
            Request::Read(ReadRequest {
                layer: Layer::Ram,
                keys: connect_read_keys(),
            }),
            Request::MessagesOn(MessageSet::Gui),
            Request::VersionPoll,
        ]
    } else {
        vec![Request::VersionPoll]
    }
}

/// The request that the program makes after `event`: the raw measurements (RAM only),
/// only after a recording has started and only when their switch is on. A failed
/// recording starts nothing.
pub(crate) fn request_after_event(event: &Event, options: DeviceOptions) -> Option<Request> {
    (options.raw_measurements && matches!(event, Event::RecordingStarted(_)))
        .then_some(Request::MessagesOn(MessageSet::Raw))
}

/// Gives each request its own tag.
pub(crate) fn tag_requests(requests: Vec<Request>) -> (TagIssuer, Vec<(Tag, Request)>) {
    let mut issuer = TagIssuer::default();
    let tagged = requests
        .into_iter()
        .map(|request| (issuer.issue(), request))
        .collect();
    (issuer, tagged)
}

/// True when the window must be painted again without input: a session lives (its
/// events and the "since last" times move), or a value of the panels is not stale yet
/// (it will turn grey). eframe paints only after input or `request_repaint`, so after a
/// disconnect the last repaint comes when the last value has turned grey.
pub(crate) fn wants_idle_repaint(has_session: bool, live: &LiveData, now: Instant) -> bool {
    has_session || live.any_fresh(now)
}

/// Said over the middle of the window while files are held over it.
const DROP_TEXT: &str = "Drop to open";

/// How much the window behind [`DROP_TEXT`] is darkened or lightened.
const DROP_VEIL: f32 = 0.85;

/// What the status bar says of the open files.
fn files_text(files: usize, points: usize) -> String {
    let word = |count: usize, one: &str| {
        let ending = if count == 1 { "" } else { "s" };
        format!("{count} {one}{ending}")
    };
    format!("{}, {}", word(files, "file"), word(points, "point"))
}

/// Draws [`DROP_TEXT`] over `area`.
fn drop_veil(ui: &egui::Ui, area: egui::Rect) {
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("drop_veil"),
    ));
    let visuals = ui.visuals();
    painter.rect_filled(area, 0.0, visuals.panel_fill.gamma_multiply(DROP_VEIL));
    painter.text(
        area.center(),
        egui::Align2::CENTER_CENTER,
        DROP_TEXT,
        egui::TextStyle::Heading.resolve(ui.style()),
        visuals.text_color(),
    );
}

/// The solution files of the plots that have no track on the map, as layers of epochs.
fn without_track<'a>(plotted: &[PlotFile<'a>]) -> Vec<FileEpochs<'a>> {
    let files = plotted.iter().map(|plotted| plotted.file);
    files
        .filter(|file| file.track().is_none())
        .map(crate::open::OpenFile::epochs)
        .collect()
}

/// What the heights of the track of `origin` are measured from: those of a receiver are
/// above the ellipsoid, those of a file say it, and a track of a KML file does not.
fn heights_of(origin: TrackOrigin, files: &Files) -> Option<Heights> {
    match origin {
        TrackOrigin::Raw(_) | TrackOrigin::Processed(_) | TrackOrigin::Unweighted(_) => {
            Some(Heights::Ellipsoid)
        }
        TrackOrigin::File(number) => files.open_file(number)?.heights(),
        TrackOrigin::Part { .. } => None,
    }
}

/// The layers of the moments: each track of `shown`, then the files of `based`.
fn time_layers<'a>(shown: &'a [Shown<'a>], based: &'a [FileEpochs<'a>]) -> Vec<&'a dyn Epochs> {
    let tracks = shown.iter().map(|one| one.track.epochs() as &dyn Epochs);
    tracks
        .chain(based.iter().map(|one| one as &dyn Epochs))
        .collect()
}

/// The layers over which the time bar goes: those of all, and while a recording is
/// selected, its epochs `own` alone.
fn bar_layers<'a>(own: Option<&'a FileEpochs<'a>>, all: &[&'a dyn Epochs]) -> Vec<&'a dyn Epochs> {
    match own {
        Some(own) => vec![own],
        None => all.to_vec(),
    }
}

/// Whether the line `Shows ..., not live` and the button **Live** have something to say:
/// a connected receiver has a track in `shown`, or `satellites` of one are on the map.
fn offers_live(shown: &[Shown<'_>], sources: &[Source<'_>], satellites: bool) -> bool {
    satellites || has_live(shown, sources)
}

/// Whether a connected receiver has a track in `shown`.
fn has_live(shown: &[Shown<'_>], sources: &[Source<'_>]) -> bool {
    shown.iter().any(|one| {
        let id = one.track.origin().receiver();
        one.state.is_some()
            && sources
                .iter()
                .any(|source| source.connected && Some(source.id) == id)
    })
}

/// What the strip of the time bar shows: the top shown solution file, else the track of
/// rtklib2 of the selected receiver, else its own track.
fn strip_of<'a>(
    plotted: &[PlotFile<'a>],
    shown: &[Shown<'a>],
    sources: &[Source<'_>],
) -> Option<StripSource<'a>> {
    if let Some(top) = plotted.first() {
        return Some(StripSource::File {
            number: top.file.number(),
            name: top.file.name(),
            series: top.file.series(),
        });
    }
    let selected = shown.iter().filter(|one| one.selected);
    // The track without the weight is beside that of rtklib2, never in its place.
    let one = selected.max_by_key(|one| {
        let origin = one.track.origin();
        (!matches!(origin, TrackOrigin::Unweighted(_)), origin)
    })?;
    Some(StripSource::Track {
        name: one.name,
        track: one.track,
        live: has_live(std::slice::from_ref(one), sources),
    })
}

/// The views of the central panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    /// The two cards at program start; it has no tab.
    Start,
    /// The globe.
    Map,
    /// The plots of the open solution files.
    Plots,
    /// The fix panel and the sky view.
    Receiver,
    /// The signal panel.
    Signals,
    /// The plots over time.
    Dashboard,
    /// The version and the RF part.
    Device,
    /// The corrections of an NTRIP caster.
    Corrections,
    /// The configuration of the receiver.
    Configuration,
    /// The message table.
    Messages,
    /// The live rtklib2 SPP solution next to the receiver solution.
    Rtklib2,
}

impl View {
    const ALL: [(View, &'static str); 10] = [
        (View::Map, "Map"),
        (View::Plots, "Plots"),
        (View::Receiver, "Fix and sky"),
        (View::Signals, "Signals"),
        (View::Dashboard, "Dashboard"),
        (View::Device, "Device"),
        (View::Corrections, "Corrections"),
        (View::Configuration, "Configuration"),
        (View::Messages, "Messages"),
        (View::Rtklib2, "rtklib2"),
    ];
}

/// The state of the program.
pub(crate) struct App {
    ctx: egui::Context,
    connection: ConnectionPanel,
    options: DeviceOptions,
    view: View,
    reference: Reference,
    /// The list of the tracks in the left panel. It stays across connections.
    layers: LayerList,
    /// The open files. They stay across connections.
    files: Files,
    /// The view Plots.
    plots: PlotsView,
    /// The moment that the user looks at, one for the whole window.
    cursor: TimeCursor,
    /// The bar under the views Map and Plots, and under each view of a selected
    /// recording.
    bar: TimeBar,
    /// The window that makes RINEX files was drawn in the last frame.
    rinex_shown: bool,
    /// The user asked for the dialog of the system; `ui` opens it, which has the window.
    dialog_wish: bool,
    /// The ground map that the user chose. It stays until the program ends.
    ground: Ground,
    /// The view Map: its camera stays across connections.
    map: MapView,
    /// The layer of the satellites of the view Map.
    satellites: SatelliteView,
    /// The numbers of the comparison for the list of the layers.
    against: Against,
    /// The known point of the program and its window.
    known: KnownPanel,
    /// The pictures of the map service. Those used last are kept, in memory only.
    pictures: Pictures,
    /// Every receiver: its data, its connection and its calculation.
    receivers: Receivers,
    /// The window that makes RINEX files. It stands after `receivers`, so that at the
    /// end of the program the connections end first and then its work.
    rinex: RinexWindow,
    /// The block of the receivers in the left panel.
    block: ReceiversPanel,
    /// What the program says in the status bar, and until when.
    notice: Option<(String, Instant)>,
    /// The time that a test set, in place of the clock of the computer.
    #[cfg(test)]
    set_now: Option<Instant>,
}

impl App {
    /// A program with no connection. `ctx` is cloned into the I/O thread. `pictures`
    /// gives the pictures of the view Map.
    pub(crate) fn new(ctx: egui::Context, pictures: Pictures) -> App {
        App::with_connection(ctx, pictures, ConnectionPanel::new())
    }

    /// [`App::new`] with the connection panel of the caller.
    fn with_connection(ctx: egui::Context, pictures: Pictures, connection: ConnectionPanel) -> App {
        App {
            ctx,
            connection,
            options: DeviceOptions::default(),
            view: View::Start,
            reference: START_REFERENCE,
            layers: LayerList::default(),
            files: Files::default(),
            plots: PlotsView::default(),
            cursor: TimeCursor::default(),
            bar: TimeBar::default(),
            rinex_shown: false,
            dialog_wish: false,
            ground: Ground::default(),
            map: MapView::default(),
            satellites: SatelliteView::default(),
            against: Against::default(),
            known: KnownPanel::default(),
            pictures,
            receivers: Receivers::new(),
            rinex: RinexWindow::default(),
            block: ReceiversPanel::default(),
            notice: None,
            #[cfg(test)]
            set_now: None,
        }
    }

    /// The time of the program: of the connections, of each frame and of its texts.
    pub(crate) fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.set_now {
            return now;
        }
        Instant::now()
    }

    /// Opens the files at `paths`, and shows them.
    pub(crate) fn open(&mut self, paths: Vec<PathBuf>) {
        if !paths.is_empty() {
            self.files.add(paths);
            self.show_files();
        }
    }

    /// Opens the recording at `path` as an entry of the list, selected. The view Map and
    /// the view Plots show its tracks, so another view gives way to the map.
    fn open_recording(&mut self, path: PathBuf) {
        let now = self.now();
        if self.receivers.open_recording(path, now).is_none() {
            self.notice = Some((FULL_TEXT.to_owned(), now + NOTICE_TIME));
        } else if !matches!(self.view, View::Map | View::Plots) {
            self.view = View::Map;
        }
        // It is read from the next frame on.
        self.ctx.request_repaint();
    }

    /// After files were added: the view Map when one is named like a KML file, which
    /// has no plots. A recording picks its view when it is found to be one. Else a
    /// view that shows files stays, and any other one gives way to the plots.
    fn show_files(&mut self) {
        match self.files.added() {
            Added::Kml => self.view = View::Map,
            Added::Other if !matches!(self.view, View::Map | View::Plots) => {
                self.view = View::Plots;
            }
            Added::Other | Added::Recordings => {}
        }
    }

    /// Takes what the files and the dialog have to give.
    fn poll_files(&mut self, ctx: &egui::Context) {
        if self.files.poll(ctx) {
            self.show_files();
        }
        for path in self.files.take_recordings() {
            self.open_recording(path);
        }
    }

    fn connect(&mut self, path: String, baud_rate: u32) {
        // No port is opened on the entry of a recording.
        if self.receivers.selected().recording().is_some() {
            return;
        }
        // Two connections of one port would each get a part of its bytes.
        if let Some(name) = self.receivers.port_user(&path, PortSystem::HERE) {
            let text = format!("This port is in use by {name}.");
            self.receivers.selected_mut().model.status = text;
            return;
        }
        let ctx = self.ctx.clone();
        let (issuer, startup) = tag_requests(startup_requests(self.options));
        match SessionHandle::spawn(
            path.clone(),
            baud_rate,
            startup.clone(),
            Box::new(move || ctx.request_repaint()),
        ) {
            Ok(handle) => {
                self.connected(&path, issuer, &startup);
                self.receivers.selected_mut().attach(handle, &path);
            }
            Err(error) => {
                let text = format!("Cannot start the connection thread: {error}");
                self.receivers.selected_mut().fail(text);
            }
        }
    }

    /// A connection starts: its data starts new. The view at program start gives way to
    /// the fix and the sky; any other view stays. The files stay.
    fn connected(&mut self, path: &str, tags: TagIssuer, startup: &[(Tag, Request)]) {
        let model = &mut self.receivers.selected_mut().model;
        model.begin_connect(path, tags, startup);
        if self.view == View::Start {
            self.view = View::Receiver;
        }
    }

    fn do_action(&mut self, action: Action) {
        match action {
            Action::Connect { path, baud_rate } => self.connect(path, baud_rate),
            Action::Disconnect => self.receivers.selected_mut().send(Command::Disconnect),
            Action::StartRecording(path) => {
                let command = Command::StartRecording(path);
                self.receivers.selected_mut().send(command);
            }
            Action::StopRecording => {
                self.receivers.selected_mut().send(Command::StopRecording);
                self.connection.refresh_record_path();
            }
            Action::MakeRinex => {
                if let Some(last) = self.receivers.selected().last_recording() {
                    self.rinex.open(&last.path);
                }
            }
            Action::OpenRecording(path) => self.open_recording(path),
            Action::Invalid(text) => self.receivers.selected_mut().model.status = text,
        }
    }
}

/// The one time that the program of a test takes for "now", and that the test gives to
/// its data.
#[cfg(test)]
pub(crate) fn test_now() -> Instant {
    static NOW: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *NOW.get_or_init(Instant::now)
}

#[cfg(test)]
impl App {
    /// The selected receiver, as the tests read it.
    pub(crate) fn entry(&self) -> &Receiver {
        self.receivers.selected()
    }

    /// The selected receiver, as the tests change it.
    pub(crate) fn entry_mut(&mut self) -> &mut Receiver {
        self.receivers.selected_mut()
    }

    /// A program whose map pictures ask nobody, with an empty list of ports. Its time
    /// stands still, so that the age of the data of a test does not depend on how fast
    /// the computer is.
    pub(crate) fn offline() -> App {
        let ctx = egui::Context::default();
        let pictures = Pictures::offline_in(&ctx);
        let mut app = App::with_connection(ctx, pictures, ConnectionPanel::offline(&[]));
        app.set_now = Some(test_now());
        app
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.draw(ui);
        if std::mem::take(&mut self.dialog_wish) {
            self.files.ask(frame);
        }
    }
}

impl App {
    /// Takes what the connections, the recordings and the files have to give.
    /// `App::logic` calls it; tests call it without an `eframe::Frame`.
    fn poll(&mut self, ctx: &egui::Context) {
        let now = self.now();
        let polled = self.receivers.poll(self.options, now);
        if polled.more {
            ctx.request_repaint();
        } else if polled.idle {
            ctx.request_repaint_after(IDLE_REPAINT);
        }
        self.poll_files(ctx);
    }

    /// Draws the window and does the actions of the user. `App::ui` calls it; tests call
    /// it without an `eframe::Frame`.
    fn draw(&mut self, ui: &mut egui::Ui) {
        let mut asked = Asked::default();
        let mut chosen = None;
        let mut config_button = None;
        let mut spp_change = None;
        let mut corrections_ask = None;
        let mut start_action = None;
        let (dropped, hovered) = ui.input(|input| {
            let dropped: Vec<PathBuf> = input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect();
            (dropped, !input.raw.hovered_files.is_empty())
        });
        self.open(dropped);
        let known_before = self.known.state();
        // A pick waits on the map alone, and Esc ends it.
        let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
        if escaped || self.view != View::Map {
            self.known.stop_pick();
        }
        let now = self.now();
        self.follow_receivers(now);
        self.update_spreads(ui, now);
        // Before the buttons that are grey while files are made.
        self.rinex.poll();
        let receiver = self.receivers.selected();
        // From two receivers on, texts say which one they are about.
        let name = (self.receivers.len() > 1).then(|| receiver.name().to_owned());
        let model = &receiver.model;
        self.notice.take_if(|(_, until)| now >= *until);
        if let Some((_, until)) = &self.notice {
            ui.ctx().request_repaint_after(*until - now);
        }
        egui::Panel::bottom("status_bar").show(ui, |ui| {
            let files = self.files.open_count();
            let status = status_bar::Status {
                notice: self.notice.as_ref().map(|(notice, _)| notice.as_str()),
                name: name.as_deref(),
                status: &model.status,
                files: (files > 0).then(|| files_text(files, self.files.points())),
                version: model.mon_ver.as_ref().map(version_text),
                satellites: self.satellites.status(),
                error: self.connection.list_error.as_deref(),
            };
            status_bar::show(ui, status);
        });
        let view = ConnectionView {
            connected: model.connected,
            recording: model.recording.clone(),
            recorded_bytes: model.recorded_bytes,
            name: receiver.name().to_owned(),
            last: receiver.last_recording().cloned(),
            busy: self.rinex.busy(),
        };
        let (view_before, selected_before) = (self.view, self.receivers.selected().id());
        // Before the left panel, which shows them.
        self.list_numbers(ui.ctx(), now);
        let barred = self.time_bar(ui, now);
        // After the bar, which moves the cursor, and before the views are drawn.
        self.follow_moment(ui.ctx());
        // The views with the bar show their satellites at its moment, the others the
        // newest.
        let moment = matches!(self.view, View::Map | View::Plots).then(|| self.cursor.at());
        egui::Panel::left("connection")
            .frame(left::frame(ui.style()))
            .resizable(false)
            .show(ui, |ui| {
                asked = left::show(
                    ui,
                    LeftPanel {
                        receivers: &self.receivers,
                        block: &mut self.block,
                        connection: &mut self.connection,
                        view: &view,
                        options: &mut self.options,
                        layers: &mut self.layers,
                        files: &self.files,
                        satellites: &mut self.satellites,
                        ground: &mut self.ground,
                        now,
                        moment: moment.flatten(),
                    },
                );
            });
        match asked.layer {
            Some(LayerAction::GoTo(origin)) => {
                self.view = View::Map;
                self.map.go_to(origin);
            }
            Some(LayerAction::GoToKml(number, row)) => {
                self.view = View::Map;
                if let Some(corners) = self.layers.kml_corners(&self.files, number, row) {
                    self.map.go_to_corners(corners);
                }
            }
            Some(LayerAction::Remove(number)) => self.files.stop(number),
            Some(LayerAction::OpenFiles) => self.dialog_wish = true,
            // A row of a file starts no calculation and copies no place.
            Some(
                LayerAction::StartCalculation
                | LayerAction::Copy(_)
                | LayerAction::DropUnweighted(_),
            )
            | None => {}
        }
        // The connection part asks for the receiver that it showed.
        if let Some(action) = asked.connection {
            self.do_action(action);
        }
        // Before the views, so that the map goes where a row asks in this frame.
        if !asked.entry.is_empty() {
            for action in asked.entry {
                self.do_entry(ui.ctx(), action);
            }
            self.follow_receivers(now);
        }
        let selected = self.receivers.selected().id();
        let several = self.receivers.len() > 1;
        egui::CentralPanel::default().show(ui, |ui| {
            let middle = ui.max_rect();
            // Wraps, so that every tab is reached in a narrow window.
            ui.horizontal_wrapped(|ui| {
                for (view, title) in View::ALL {
                    ui.selectable_value(&mut self.view, view, title);
                    // The views of files stand apart from those of the receiver.
                    if view == View::Plots {
                        ui.separator();
                    }
                }
            });
            ui.separator();
            if self.view != View::Map {
                self.map.leave(&mut self.pictures);
                self.satellites.counts = None;
            }
            // The moment under the pointer of a plot holds only while the plots show.
            if self.view != View::Plots {
                let before = self.cursor.at();
                self.cursor.leave();
                if self.cursor.at() != before {
                    ui.ctx().request_repaint();
                }
            }
            // The bar of this frame is drawn already.
            if barred && !self.holds_bar() {
                ui.ctx().request_repaint();
            }
            match self.view {
                View::Start => {
                    let asking = self.files.asking();
                    let chosen = start::show(ui, &mut self.connection, asking);
                    self.dialog_wish |= chosen.open;
                    start_action = chosen.connection;
                }
                View::Map => self.map_view(ui, now, barred),
                View::Plots => {
                    let dark = ui.visuals().dark_mode;
                    // Recordings lie on top, as on the map.
                    let mut plotted = Vec::new();
                    let mut recorded = false;
                    for (origin, file) in self.receivers.iter().flat_map(Receiver::plots) {
                        recorded = true;
                        plotted.extend(self.layers.plot_of(origin, file, dark));
                    }
                    plotted.extend(self.layers.plot_files(&self.files, dark));
                    let any_open = recorded || self.files.open_files().next().is_some();
                    self.plots.only_kml = !any_open && self.files.open_count() > 0;
                    // Without a file the view holds the button, off while the dialog
                    // is open.
                    let enabled = any_open || !self.files.asking();
                    let plots = &mut self.plots;
                    plots.set_known(self.known.place());
                    let wish = ui
                        .add_enabled_ui(enabled, |ui| {
                            plots.show_with(&mut self.cursor, ui, &plotted, any_open)
                        })
                        .inner;
                    self.dialog_wish |= wish;
                    if self.plots.take_wants_point() {
                        self.known.open();
                        ui.ctx().request_repaint();
                    }
                }
                view => {
                    if several {
                        chosen = receivers::view_line(ui, &self.receivers, now);
                    }
                    // Scroll places and open parts of two receivers do not mix.
                    let inner = ui.push_id(selected, |ui| self.receiver_view(ui, view, now));
                    (config_button, spp_change, corrections_ask) = inner.inner;
                }
            }
            if hovered {
                drop_veil(ui, middle);
            }
        });
        // What the views ask for goes to the receiver that they showed.
        if let Some(action) = start_action {
            self.do_action(action);
        }
        if let Some(ask) = corrections_ask {
            self.do_corrections(ask, now);
        }
        if let Some(button) = config_button {
            self.receivers.selected_mut().do_config_button(button);
        }
        if let Some(change) = spp_change {
            let receiver = self.receivers.selected_mut();
            let has_session = receiver.has_session();
            let steps = match change {
                SwitchChange::Run(on) => receiver.spp_switch.set(on, has_session),
                SwitchChange::Method(rtk) => receiver.spp_switch.set_method(rtk, has_session),
                SwitchChange::Weight(on) => receiver.spp_switch.set_weight(on, has_session),
            };
            receiver.do_spp_steps_at(steps, now);
        }
        if let Some(id) = chosen {
            self.receivers.select(id);
        }
        // The bar and the moment of another view or entry come with the next frame.
        if (view_before, selected_before) != (self.view, self.receivers.selected().id()) {
            ui.ctx().request_repaint();
        }
        self.rinex_shown = self.rinex.show(ui.ctx()).is_some();
        self.known_window(ui.ctx());
        // The views are drawn before the window, so a change shows in the next frame.
        if self.known.state() != known_before {
            ui.ctx().request_repaint();
        }
    }

    /// Draws the window of the known point, and makes the views use what it changed.
    fn known_window(&mut self, ctx: &egui::Context) {
        // The satellites leave no ground to click.
        if self.map.sky_drawn {
            self.known.stop_pick();
        }
        let can_pick = !self.map.sky_drawn;
        match self.known.show(ctx, &self.files, can_pick) {
            Some(Change::Used | Change::Set) => {
                self.map.compare.reference = Some(Chosen::Point);
            }
            Some(Change::Removed) => {
                let chosen = &mut self.map.compare.reference;
                chosen.take_if(|chosen| *chosen == Chosen::Point);
            }
            None => (),
        }
        // A pick is on the map.
        if self.known.picking() && self.view != View::Map {
            self.view = View::Map;
        }
    }

    /// Makes the rows of the left panel, their states and the fields of the connection
    /// follow the receivers.
    fn follow_receivers(&mut self, now: Instant) {
        let listed: Vec<(ReceiverId, bool)> = self
            .receivers
            .iter()
            .map(|one| (one.id(), is_listed(one)))
            .collect();
        self.layers.follow(&self.files, &listed);
        for one in self.receivers.iter() {
            let unweighted = one.model.tracks.has(TrackOrigin::Unweighted(one.id()));
            self.layers.note_unweighted(one.id(), unweighted);
            if one.recording().is_some() {
                self.layers.note_recording(one.id());
            } else {
                let states = one.model.position_states(one.spp_switch.is_on(), now);
                self.layers.note_states(one.id(), states);
            }
        }
        let ids: Vec<ReceiverId> = listed.iter().map(|&(id, _)| id).collect();
        self.connection.set_in_use(self.receivers.ports_in_use());
        let selected = self.receivers.selected();
        let id = selected.id();
        // A recording has no connection fields.
        if selected.recording().is_some() {
            return;
        }
        // One receiver alone keeps the plain file name.
        let receivers = self.receivers.iter();
        let several = receivers.filter(|one| one.recording().is_none()).count() > 1;
        let receiver = several.then(|| (selected.name(), id.number() + 1));
        self.connection.look_at(id, &ids, receiver);
    }

    /// Calculates the next spread of the rows of the receivers. While a row waits for
    /// its turn, the window is painted again.
    fn update_spreads(&mut self, ui: &egui::Ui, now: Instant) {
        let busy = ui.input(|i| {
            i.pointer.any_down()
                || i.smooth_scroll_delta() != egui::Vec2::ZERO
                || i.zoom_delta() != 1.0
        });
        let frame = ui.ctx().cumulative_frame_nr();
        let entries = self.receivers.iter();
        let stores = entries.map(|one| (&one.model.tracks, one.model.connected));
        if self.layers.update_spreads(stores, busy, now, frame) {
            ui.ctx().request_repaint();
        }
    }

    /// Gives the rows of the left panel the numbers of the comparison: how far each
    /// shown track is from the reference of the card, while the comparison is on.
    fn list_numbers(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.map.compare.on {
            self.against.clear();
            self.layers.note_numbers(None);
            return;
        }
        let (sources, _) = self.receivers.for_map();
        let shown = self.layers.shown_all(&sources, &self.files, false);
        let point = self.known.place().is_some();
        let reference = reference_of(&shown, self.map.compare.reference, point);
        let with = reference.and_then(|reference| match reference {
            Referred::Track(at) => Some(With::Track(at)),
            Referred::Point => Some(With::Point {
                place: self.known.place()?,
                revision: self.known.revision(),
            }),
        });
        let tracks: Vec<against::Of<'_>> = shown
            .iter()
            .filter_map(|one| {
                let origin = one.track.origin();
                Some(against::Of {
                    origin,
                    name: one.name,
                    id: one.track.id(),
                    revision: one.track.revision(),
                    points: one.track.weak_points().upgrade()?,
                    heights: heights_of(origin, &self.files),
                })
            })
            .collect();
        // A track that is left out would move the place of the reference.
        debug_assert_eq!(tracks.len(), shown.len());
        let listed = self.against.update(&tracks, with, now, ctx);
        self.layers.note_numbers(Some(listed));
    }

    /// Whether the view is one that holds the time bar: Map and Plots, and while a
    /// recording is selected, every view but that of the start.
    fn holds_bar(&self) -> bool {
        match self.view {
            View::Map | View::Plots => true,
            View::Start => false,
            _ => self.receivers.selected().timeline().is_some(),
        }
    }

    /// Whether the view Map shows the satellites of a connected receiver: at a moment
    /// they are its past.
    fn satellites_live(&self) -> bool {
        let selected = self.receivers.selected();
        self.view == View::Map
            && self.satellites.shown
            && selected.model.connected
            && selected.recording().is_none()
            && selected.model.live.sat.is_some()
    }

    /// Fits the moment to the layers of the bar, and draws the time bar in the views
    /// that hold it when they give two or more moments. Returns whether it is drawn.
    fn time_bar(&mut self, ui: &mut egui::Ui, now: Instant) -> bool {
        let dark = ui.visuals().dark_mode;
        let holds = self.holds_bar();
        let own = self.receivers.selected().timeline();
        let own = own.as_ref().map(Timeline::layer);
        let satellites = self.satellites_live();
        let (sources, _) = self.receivers.for_map();
        let shown = self.layers.shown_all(&sources, &self.files, dark);
        let plotted = self.layers.plot_files(&self.files, dark);
        let based = without_track(&plotted);
        let all = time_layers(&shown, &based);
        let layers = bar_layers(own.as_ref(), &all);
        // A plot shows every file also while a recording is selected, so a moment of
        // any of them stays there.
        if self.view == View::Plots && own.is_some() {
            let any: Vec<_> = all.iter().chain(&layers).copied().collect();
            self.cursor.settle(&any);
        } else {
            self.cursor.settle(&layers);
        }
        let scale = time_bar::range(&layers);
        // One moment leaves nothing to choose, and there is no bar to go back with.
        if scale.is_none() {
            self.cursor.forget();
        }
        // Nothing runs that is not seen.
        if !holds {
            self.cursor.pause();
            return false;
        }
        let Some(scale) = scale else {
            return false;
        };
        let bar = Bar {
            layers: &layers,
            scale,
            // The strip of a recording is that of its own track, not of a file.
            strip: match own {
                Some(_) => strip_of(&[], &shown, &sources),
                None => strip_of(&plotted, &shown, &sources),
            },
            // A recording ends at its last epoch and has no newer data to go to.
            live: own.is_none() && offers_live(&shown, &sources, satellites),
            keys: !self.rinex_shown && !self.known.is_open(),
            now,
        };
        self.bar.show(ui, &mut self.cursor, &bar);
        true
    }

    /// Asks the selected recording for the moment of the cursor, when the view shows
    /// its data at a moment: a view of the receiver, or the satellites of the map.
    fn follow_moment(&mut self, ctx: &egui::Context) {
        let wanted = match self.view {
            View::Start | View::Plots => false,
            View::Map => self.satellites.shown,
            _ => true,
        };
        if wanted {
            let (at, ctx) = (self.cursor.at(), ctx.clone());
            let wake = Arc::new(move || ctx.request_repaint());
            self.receivers.selected_mut().show_moment(at, wake);
        }
    }

    /// Draws the view Map: every receiver and every file. `barred`: the time bar is
    /// drawn in this frame.
    fn map_view(&mut self, ui: &mut egui::Ui, now: Instant, barred: bool) {
        let dark = self.ground.dark(ui.visuals().dark_mode);
        // The model of a recording holds the satellites of the moment of the bar, else of
        // its end.
        let (_, seen_at) = self.receivers.selected().times(now);
        let recording = self.receivers.selected().recording().is_some();
        let own = self.receivers.selected().timeline();
        let own = own.as_ref().map(Timeline::layer);
        let satellites = self.satellites_live();
        let bases: Vec<Base> = self
            .receivers
            .iter()
            .filter(|one| one.corrections.show_base)
            .filter_map(|one| {
                Some(Base {
                    station: one.corrections.base()?,
                    receiver: receiver_position(&one.model.tracks, self.cursor.at()),
                    name: one.name().to_owned(),
                })
            })
            .collect();
        let (sources, selected) = self.receivers.for_map();
        let shown = self.layers.shown_all(&sources, &self.files, dark);
        let kml = self.layers.kml_shown(&self.files);
        let all = self.layers.all_boxes(&sources);
        // A box of the left panel may have changed since the bar was drawn.
        let plotted = self.layers.plot_files(&self.files, dark);
        let based = without_track(&plotted);
        let layers = time_layers(&shown, &based);
        let of_bar = bar_layers(own.as_ref(), &layers);
        self.cursor.settle(&of_bar);
        let scale = time_bar::range(&of_bar);
        if scale.is_some() != barred {
            ui.ctx().request_repaint();
        }
        let moment = self.cursor.at();
        let marks = moment.map(|at| cursor::marks(&layers, at));
        let shows = moment.filter(|_| offers_live(&shown, &sources, satellites));
        let shows = shows.map(|at| {
            let days = scale.as_ref().is_some_and(time_bar::days);
            let time = time_bar::short_text(at, days);
            format!("Shows {time}, not live")
        });
        let heights: Vec<_> = shown
            .iter()
            .map(|one| heights_of(one.track.origin(), &self.files))
            .collect();
        let tracks = Tracks {
            compared: Compared {
                at: moment,
                end: own.as_ref().and_then(Epochs::span).map(|[_, last]| last),
                heights: &heights,
                point: self.known.point(),
            },
            moment: marks.as_deref(),
            playing: self.cursor.playing(),
            shows: shows.as_deref(),
            shown: &shown,
            kml: &kml,
            known: sources.iter().any(|one| !one.tracks.tracks().is_empty()),
            now,
            all,
            bases: &bases,
        };
        let map = GroundMap {
            ground: self.ground,
            pictures: &mut self.pictures,
            dark,
        };
        let receiver = sources.iter().find(|one| one.selected);
        let sky = Sky {
            view: &mut self.satellites,
            at: SkyAt::of(
                selected.past,
                selected.satellites,
                selected.sat,
                moment,
                recording,
                seen_at,
            ),
            known: selected.sat.is_some(),
            satellites: selected.satellites,
            receiver: receiver.and_then(|one| receiver_position(one.tracks, moment)),
            recording,
        };
        let compared = (self.map.compare.on, self.map.compare.reference);
        self.map.picking = self.known.picking();
        let asked = self.map.show(ui, tracks, map, Some(sky));
        // The left panel is drawn before this view.
        if compared != (self.map.compare.on, self.map.compare.reference) {
            ui.ctx().request_repaint();
        }
        if let Some(point) = self.map.picked.take() {
            self.known.picked(point);
            self.map.compare.reference = Some(Chosen::Point);
            ui.ctx().request_repaint();
        }
        if std::mem::take(&mut self.map.wants_point) {
            self.known.open();
            ui.ctx().request_repaint();
        }
        let changed = match self.map.click.take() {
            Some(MarkClick::One(mark)) => self.cursor.click(mark),
            Some(MarkClick::Double) => self.cursor.take_back(),
            None => false,
        };
        if changed {
            ui.ctx().request_repaint();
        }
        if let Some((position, on)) = asked {
            for id in self.layers.set_all(position, on) {
                self.receivers.start_calculation(id);
            }
            // The left panel is drawn before this view.
            ui.ctx().request_repaint();
        }
    }

    /// Does what the user asked for in the view Corrections.
    fn do_corrections(&mut self, ask: Ask, now: Instant) {
        let ctx = self.ctx.clone();
        let corrections = &mut self.receivers.selected_mut().corrections;
        match ask {
            Ask::GetList => corrections.get_list(move || ctx.request_repaint()),
            Ask::Connect => {
                let wake = Box::new(move || ctx.request_repaint());
                corrections.connect(crate::recorder::gpst_now(), wake);
            }
            Ask::Disconnect => corrections.disconnect(now),
        }
        // What was asked for shows in the next frame.
        self.ctx.request_repaint();
    }

    /// Draws `view`, one of the views of the selected receiver. Returns the button of
    /// the configuration, the change of rtklib2 and what the view Corrections asks
    /// for.
    fn receiver_view(
        &mut self,
        ui: &mut egui::Ui,
        view: View,
        now: Instant,
    ) -> (Option<ConfigButton>, Option<SwitchChange>, Option<Ask>) {
        let name = (self.receivers.len() > 1).then(|| self.receivers.selected().name().to_owned());
        let receiver = self.receivers.selected_mut();
        let (view_time, now) = receiver.times(now);
        let recording = receiver.recording().is_some();
        let has_epochs = receiver.replay().is_some_and(Replay::has_epochs);
        let second = TrackOrigin::Unweighted(receiver.id());
        let unweighted = receiver.model.tracks.has(second);
        let switch = &receiver.spp_switch;
        let corrections = &mut receiver.corrections;
        let model = &mut receiver.model;
        let ended = model.has_ended();
        let live = &model.live;
        match view {
            View::Receiver => {
                ui.columns(2, |columns| {
                    fix::show(&mut columns[0], live, now, recording);
                    let chosen = &mut self.satellites.chosen;
                    sky::show(&mut columns[1], live.sat.as_ref(), now, chosen, recording);
                });
            }
            View::Signals => {
                let chosen = &mut self.satellites.chosen;
                signals::show(ui, live.sig.as_ref(), now, chosen, recording);
            }
            View::Dashboard => {
                let reference = &mut self.reference;
                dashboard::show(ui, &model.history, reference, view_time, now, recording);
            }
            View::Device => {
                let ver = model.mon_ver.as_ref();
                device::show(ui, ver, live.rf.as_ref(), ended, recording, now);
            }
            View::Corrections => {
                let seen = corrections::Seen {
                    recording,
                    live,
                    receiver: receiver_position(&model.tracks, None),
                    age_limit_is_zero: model.age_limit_is_zero(),
                    now,
                };
                return (None, None, corrections::show(ui, corrections, &seen));
            }
            View::Configuration if recording => {
                ui.heading("Configuration");
                ui.label(RECORDING_CONFIG_TEXT);
                ui.label(RECORDING_CONFIG_HINT);
            }
            View::Configuration => {
                let connected = model.connected;
                let seen = config::Seen { live, now };
                let name = name.as_deref();
                let button = config::show_for(ui, &mut model.config, connected, name, &seen);
                model.note_configuration_drawn();
                return (button, None, None);
            }
            View::Messages => {
                let stats = model.stats.as_ref();
                messages::show(ui, &model.counts, stats, view_time, ended, recording);
            }
            View::Rtklib2 => {
                let change = rtklib2::show(
                    ui,
                    &model.spp,
                    &model.history,
                    switch,
                    match recording {
                        true => Feed::Recording {
                            has_epochs,
                            unweighted,
                        },
                        false => Feed::Port {
                            connected: model.connected,
                        },
                    },
                    view_time,
                    now,
                );
                return (None, change, None);
            }
            View::Start | View::Map | View::Plots => {}
        }
        (None, None, None)
    }

    /// Does what the user asked for in the block of the receivers.
    fn do_entry(&mut self, ctx: &egui::Context, action: EntryAction) {
        match action {
            EntryAction::Add => {
                self.receivers.add_selected();
            }
            EntryAction::Select(id) => self.receivers.select(id),
            EntryAction::ShowBase(id, on) => self.receivers.show_base(id, on),
            EntryAction::Rename(id, name) => self.receivers.rename(id, &name),
            EntryAction::GoTo(id) => {
                let receiver = self.receivers.get(id);
                let origin = receiver.and_then(|one| go_to_origin(one, &self.layers));
                if let Some(origin) = origin {
                    self.view = View::Map;
                    self.map.go_to(origin);
                }
            }
            EntryAction::Copy(id) => {
                let receiver = self.receivers.get(id);
                if let Some(origin) = receiver.and_then(copy_origin) {
                    self.copy_place(ctx, origin);
                }
            }
            EntryAction::Move(id, step) => self.receivers.move_by(id, step),
            EntryAction::Remove(id) => self.receivers.remove(id),
            EntryAction::Row(id, action) => self.do_row(ctx, id, action),
            EntryAction::ComputeAgain(id) => {
                self.receivers.compute_again(id);
                // It starts in the next poll.
                ctx.request_repaint();
            }
            EntryAction::DropAgain(id) => self.receivers.drop_again(id),
            EntryAction::MakeRinex(id) => {
                let recording = self.receivers.get(id).and_then(Receiver::recording);
                if let Some(recording) = recording {
                    self.rinex.open(recording.path());
                }
            }
        }
    }

    /// Does what a row of a position of the receiver `id` asks for.
    fn do_row(&mut self, ctx: &egui::Context, id: ReceiverId, action: LayerAction) {
        match action {
            LayerAction::GoTo(origin) => {
                self.view = View::Map;
                self.map.go_to(origin);
            }
            LayerAction::StartCalculation => self.receivers.start_calculation(id),
            LayerAction::Copy(origin) => self.copy_place(ctx, origin),
            LayerAction::DropUnweighted(id) => self.receivers.drop_again(id),
            LayerAction::GoToKml(..) | LayerAction::Remove(_) | LayerAction::OpenFiles => {}
        }
    }

    /// Puts the newest place of the track of `origin` on the clipboard. It goes there
    /// alone: the notice that says so holds the name of the receiver only.
    fn copy_place(&mut self, ctx: &egui::Context, origin: TrackOrigin) {
        let of = origin.receiver().and_then(|id| self.receivers.get(id));
        let tracks = of.map_or(&[][..], |of| of.model.tracks.tracks());
        let track = tracks.iter().find(|track| track.origin() == origin);
        if let (Some(of), Some(text)) = (of, track.and_then(place_to_copy)) {
            let notice = format!("Latitude and longitude of {} copied.", of.name());
            ctx.copy_text(text);
            self.notice = Some((notice, self.now() + NOTICE_TIME));
            // The status bar of this frame is drawn already.
            ctx.request_repaint();
        }
    }
}

// The draw tests rely on two checks that are on only in a build with debug assertions:
// the id clash check of egui 0.38.0, which is on by default only then (`warn_on_id_clash`
// is `cfg!(debug_assertions)` in `egui-0.38.0/src/memory/mod.rs`; the option can be read
// at run time, the check itself has no `cfg`), and the 10 s lock check of epaint 0.38.0,
// which exists only then (`epaint-0.38.0/src/mutex.rs`). Without debug
// assertions a second lock on one thread waits for ever when one of the two locks is a
// write lock, so a test would hang and not fail. So this module is not built in a test
// build without debug assertions (for example `cargo test --release`); such a run has
// none of the draw tests.
#[cfg(all(test, debug_assertions))]
mod again_tests;
#[cfg(all(test, debug_assertions))]
mod compare_size_tests;
#[cfg(all(test, debug_assertions))]
mod compare_tests;

#[cfg(test)]
mod corrections_tests;

#[cfg(all(test, debug_assertions))]
mod draw_tests;

#[cfg(all(test, debug_assertions))]
mod file_tests;

#[cfg(all(test, debug_assertions))]
mod kml_tests;
#[cfg(all(test, debug_assertions))]
mod known_tests;

#[cfg(all(test, debug_assertions))]
mod recording_tests;

#[cfg(all(test, debug_assertions))]
mod guide_images;

#[cfg(all(test, debug_assertions))]
mod replay_tests;

#[cfg(all(test, debug_assertions))]
mod satellite_tests;

#[cfg(all(test, debug_assertions))]
mod time_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_spp::Method;
    use crate::message::Decoded;
    use crate::model::tests::{
        connected_model, receiver_epoch, solved_epoch, track_lengths, ver_decoded,
    };
    use crate::session::{PortCorrections, RequestOutcome, RequestReport, StreamStats};
    use crate::track::TrackOrigin;
    use rtklib2_formats::ubx::cfg::{AckOutcome, ValGetResult};
    use rtklib2_formats::ubx::{Frame, ReaderStats};

    #[test]
    fn both_switches_start_on() {
        let options = DeviceOptions::default();
        assert!(options.gui_messages);
        assert!(options.raw_measurements);
    }

    // A new run has its own counts and track of rtklib2: after a change of the weight,
    // and after the switch off and on. A change of the weight keeps the differences and
    // marks the change; off and on removes both. The receiver track and the status
    // text stay. With a session open a change of the weight sends the command of the
    // change and no request to the receiver.
    #[test]
    fn a_new_run_starts_the_values_of_rtklib2_again() {
        let mut app = App::offline();
        app.entry_mut().model = connected_model(Vec::new());
        let (session, commands) = SessionHandle::without_thread();
        app.entry_mut().set_session(session);
        assert!(app.entry_mut().spp_switch.set(true, false).is_empty());
        let filled = |app: &mut App, differences: usize| {
            let run = app.entry().model.spp.run().expect("a run");
            receiver_epoch(&mut app.entry_mut().model, 1000, true);
            let mut update =
                crate::live_spp::tests::update(1, vec![solved_epoch()], Instant::now());
            update.run = run;
            app.entry_mut().model.apply(Event::Spp(update));
            let kept = app
                .entry()
                .model
                .history
                .differences(Instant::now())
                .count();
            assert_eq!(kept, differences);
            assert_eq!(app.entry().model.spp.counts().paired, 1);
        };
        let steps = app.entry_mut().spp_switch.on_connect();
        app.entry_mut().do_spp_steps(steps);
        filled(&mut app, 1);
        let status = app.entry().model.status.clone();
        // The commands of the start.
        assert!(commands.try_iter().count() > 0);
        let weighted = !app.entry().spp_switch.is_weighted();
        let steps = app.entry_mut().spp_switch.set_weight(weighted, true);
        app.entry_mut().do_spp_steps(steps);
        let run = app.entry().model.spp.run().expect("a run");
        assert_eq!(run.is_weighted(), weighted);
        let sent: Vec<Command> = commands.try_iter().collect();
        assert_eq!(sent, [Command::ChangeSpp(run)]);
        let empty = |app: &App, differences: usize, states: &[bool]| {
            let history = &app.entry().model.history;
            assert_eq!(history.differences(Instant::now()).count(), differences);
            let marks = history.run_marks(Instant::now());
            let now = marks.map(|mark| mark.now == Method::Single { weighted: true });
            assert_eq!(now.collect::<Vec<_>>(), states);
            assert_eq!(app.entry().model.spp.counts(), Default::default());
            assert!(app.entry().model.spp.newest().is_none());
        };
        empty(&app, 1, &[weighted]);
        assert_eq!(track_lengths(&app.entry().model), [(TrackOrigin::RAW, 1)]);
        assert_eq!(app.entry().model.status, status);
        assert!(app.entry_mut().model.take_outbox().is_empty());
        filled(&mut app, 2);
        for on in [false, true] {
            let steps = app.entry_mut().spp_switch.set(on, true);
            app.entry_mut().do_spp_steps(steps);
        }
        empty(&app, 0, &[]);
    }

    fn hand_made_options() -> [DeviceOptions; 4] {
        let option = |gui_messages, raw_measurements| DeviceOptions {
            gui_messages,
            raw_measurements,
        };
        [
            option(true, true),
            option(true, false),
            option(false, true),
            option(false, false),
        ]
    }

    // S2, part 1: for the four values of the switches the startup requests are exactly
    // the list in the doc of `startup_requests`, written here by hand. The eight keys
    // are the Key IDs of 6.9.11, also by hand: the six of the GUI, then RXM-RAWX and
    // RXM-SFRBX.
    #[test]
    fn s2_the_startup_requests_are_the_list_of_the_record() {
        let msgout_keys: Vec<KeyId> = [
            0x2091_0009,
            0x2091_0036,
            0x2091_003b,
            0x2091_0018,
            0x2091_0348,
            0x2091_035c,
            0x2091_02a7,
            0x2091_0234,
        ]
        .into_iter()
        .map(KeyId::new)
        .collect();
        for options in hand_made_options() {
            let expected = if options.gui_messages {
                vec![
                    Request::Read(ReadRequest {
                        layer: Layer::Ram,
                        keys: msgout_keys.clone(),
                    }),
                    Request::MessagesOn(MessageSet::Gui),
                    Request::VersionPoll,
                ]
            } else {
                vec![Request::VersionPoll]
            };
            assert_eq!(startup_requests(options), expected, "{options:?}");
        }
    }

    /// The name of an event kind. The `match` has no catch-all arm: a new kind of event
    /// does not compile until this test knows it (S2).
    fn event_kind(event: &Event) -> &'static str {
        match event {
            Event::Opened => "opened",
            Event::Message(..) => "message",
            Event::Stats(_) => "stats",
            Event::Report(_) => "report",
            Event::SendFailed(_) => "send failed",
            Event::RecordingStarted(_) => "recording started",
            Event::RecordingStopped { .. } => "recording stopped",
            Event::RecordingFailed(_) => "recording failed",
            Event::Disconnected(_) => "disconnected",
            Event::Spp(_) => "spp",
            Event::Corrections(_) => "corrections",
        }
    }

    /// One event of each kind, and a report of each outcome.
    fn all_events() -> Vec<Event> {
        let report = |outcome| {
            Event::Report(RequestReport {
                tag: Tag::test(0),
                class_id: Some((0x06, 0x8b)),
                outcome,
                uncertain: false,
            })
        };
        let stats = StreamStats {
            bytes_read: 0,
            reader: ReaderStats::default(),
            dropped_events: 0,
            recorded_bytes: 0,
        };
        vec![
            Event::Opened,
            Event::Message(ver_decoded(), Instant::now()),
            Event::Stats(stats),
            report(RequestOutcome::Sent),
            report(RequestOutcome::Ack(AckOutcome::Acked)),
            report(RequestOutcome::Ack(AckOutcome::Rejected)),
            report(RequestOutcome::Ack(AckOutcome::NoAnswer)),
            report(RequestOutcome::Read(ValGetResult {
                answer: None,
                outcome: AckOutcome::Acked,
            })),
            report(RequestOutcome::NotSent("x".to_owned())),
            Event::SendFailed("x".to_owned()),
            Event::RecordingStarted(PathBuf::from("a.ubx")),
            Event::RecordingStopped {
                path: PathBuf::from("a.ubx"),
                bytes: 0,
            },
            Event::RecordingFailed("x".to_owned()),
            Event::Spp(crate::live_spp::tests::update(
                1,
                Vec::new(),
                Instant::now(),
            )),
            Event::Corrections(PortCorrections::FileFailed("x".to_owned())),
            Event::Disconnected("x".to_owned()),
        ]
    }

    // S2, part 2: for every kind of event and every value of the switches the request
    // after the event is none, or the RAM-only raw message switch after a started
    // recording with its switch on. No result is a request of a user action.
    #[test]
    fn s2_no_event_makes_a_user_request() {
        let events = all_events();
        let mut kinds: Vec<&str> = events.iter().map(event_kind).collect();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(kinds.len(), 11, "every kind of event is in the list");
        for options in hand_made_options() {
            for event in &events {
                let request = request_after_event(event, options);
                let started = matches!(event, Event::RecordingStarted(_));
                match request {
                    None => assert!(!(started && options.raw_measurements), "{event:?}"),
                    Some(request) => {
                        assert!(started && options.raw_measurements, "{event:?}");
                        assert_eq!(request, Request::MessagesOn(MessageSet::Raw));
                    }
                }
            }
        }
    }

    // The raw VALSET follows a started recording only when its switch is on; no
    // other event makes it, in particular not a failed recording.
    #[test]
    fn the_raw_valset_follows_a_started_recording_only_when_its_switch_is_on() {
        let on = DeviceOptions {
            gui_messages: false,
            raw_measurements: true,
        };
        let off = DeviceOptions {
            gui_messages: true,
            raw_measurements: false,
        };
        let started = Event::RecordingStarted(PathBuf::from("a.ubx"));
        assert_eq!(
            request_after_event(&started, on),
            Some(Request::MessagesOn(MessageSet::Raw))
        );
        assert!(request_after_event(&started, off).is_none());
        let failed = Event::RecordingFailed("Cannot create a.ubx".to_owned());
        assert!(request_after_event(&failed, on).is_none());
    }

    // With no session, a repaint is asked for while a value is younger than 3 s.
    #[test]
    fn idle_repaint_follows_the_session_and_the_fresh_values() {
        let base = Instant::now();
        let at = |s: u64| base + Duration::from_secs(s);
        let mut live = LiveData::default();
        assert!(!wants_idle_repaint(false, &live, at(0)), "no data");
        assert!(wants_idle_repaint(true, &live, at(0)), "a session lives");
        live.take(
            Decoded::from_frame(&Frame::new(0x01, 0x04, vec![0u8; 18]).unwrap()),
            at(0),
        );
        assert!(wants_idle_repaint(false, &live, at(2)), "younger than 3 s");
        assert!(
            wants_idle_repaint(false, &live, at(3)),
            "exactly 3 s is fresh"
        );
        assert!(!wants_idle_repaint(false, &live, at(4)), "all stale");
        assert!(wants_idle_repaint(true, &live, at(4)), "a session lives");
    }

    // Only MON-RF is fresh: the window still asks for a repaint (3.14.9, MON-RF).
    #[test]
    fn idle_repaint_when_only_rf_is_fresh() {
        let base = Instant::now();
        let at = |s: u64| base + Duration::from_secs(s);
        let mut live = LiveData::default();
        live.take(
            Decoded::from_frame(&Frame::new(0x0a, 0x38, vec![0u8; 4]).unwrap()),
            at(0),
        );
        assert!(wants_idle_repaint(false, &live, at(3)));
        assert!(!wants_idle_repaint(false, &live, at(4)));
    }
}
