//! The connection panel: port, baud rate, connect and recording. Each receiver has
//! its own fields; the panel shows those of one of them.

use std::collections::BTreeMap;
use std::path::PathBuf;

use eframe::egui;
use rtklib2_stream::serial::{SerialSettings, available_ports};

use crate::panels::rinex::make_rinex_button;
use crate::receivers::Recorded;
use crate::receivers::{PortSystem, ReceiverId};
use crate::recorder::{default_file_name_now, named_for};
use crate::rinex;
use crate::solution_file;

/// Part of a port path that marks a u-blox USB port on macOS.
const MACOS_USB_MARK: &str = "usbmodem";

/// Part of a port path that marks a u-blox USB port on Linux.
const LINUX_USB_MARK: &str = "ttyACM";

/// Width of the text fields.
pub(crate) const FIELD_WIDTH: f32 = 220.0;

/// The button of the last recording that opens it.
const OPEN_LAST_TEXT: &str = "Open";

/// What the user asked for in the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Open this port.
    Connect {
        /// Path of the port.
        path: String,
        /// Baud rate.
        baud_rate: u32,
    },
    /// Close the port.
    Disconnect,
    /// Record to this file.
    StartRecording(PathBuf),
    /// Stop the recording.
    StopRecording,
    /// Open the window that makes RINEX files at the last recording of the receiver.
    MakeRinex,
    /// Open the last recording of the receiver as an entry of the list.
    OpenRecording(PathBuf),
    /// The input is wrong; the text is for the status bar.
    Invalid(String),
}

/// What the panel needs to know about the connection.
pub(crate) struct ConnectionView {
    /// A connection thread exists.
    pub(crate) connected: bool,
    /// The file that is recorded now.
    pub(crate) recording: Option<PathBuf>,
    /// Bytes written to the recording file.
    pub(crate) recorded_bytes: u64,
    /// The name of the receiver.
    pub(crate) name: String,
    /// The last recording of the receiver that has ended.
    pub(crate) last: Option<Recorded>,
    /// `Some`: RINEX files are being made, and why no other ones can be.
    pub(crate) busy: Option<&'static str>,
}

/// The index of the port that is pre-selected: the first path that contains
/// `usbmodem` (macOS) or `ttyACM` (Linux).
pub(crate) fn preferred_port(ports: &[String]) -> Option<usize> {
    ports
        .iter()
        .position(|port| port.contains(MACOS_USB_MARK) || port.contains(LINUX_USB_MARK))
}

/// Checks the text of the baud rate field.
pub(crate) fn parse_baud_rate(text: &str) -> Result<u32, String> {
    match text.trim().parse::<u32>() {
        Ok(rate) if rate > 0 => Ok(rate),
        _ => Err(format!("Wrong baud rate: \"{}\"", text.trim())),
    }
}

/// The text of the recording file field after a refresh. A field that still holds the
/// name that the program made (`auto`) gets the `fresh` name; a field that the user
/// edited keeps its text.
pub(crate) fn refreshed_record_path(current: &str, auto: &str, fresh: &str) -> String {
    if current == auto {
        fresh.to_owned()
    } else {
        current.to_owned()
    }
}

/// The first port without a connection that is preferred.
fn free_port(ports: &[String], in_use: &[(String, String)]) -> Option<String> {
    let free: Vec<String> = ports
        .iter()
        .filter(|port| used_by(in_use, port).is_none())
        .cloned()
        .collect();
    preferred_port(&free).map(|index| free[index].clone())
}

/// The name of the receiver whose connection has the port at `path`.
fn used_by<'a>(in_use: &'a [(String, String)], path: &str) -> Option<&'a str> {
    let user = in_use
        .iter()
        .find(|(port, _)| PortSystem::HERE.same_port(port, path));
    user.map(|(_, name)| name.as_str())
}

/// The fields of one receiver while the panel shows another one.
struct Fields {
    path: String,
    baud_text: String,
    record_path: String,
    auto_record_path: String,
    record_plain: String,
}

/// The state of the connection panel.
pub(crate) struct ConnectionPanel {
    ports: Vec<String>,
    path: String,
    baud_text: String,
    record_path: String,
    /// The last default name that the program put in `record_path`.
    auto_record_path: String,
    /// The default name of that time without the name of a receiver.
    record_plain: String,
    /// The name and number of the receiver, with two receivers or more.
    receiver: Option<(String, usize)>,
    /// Text of the last failure of the port list.
    pub(crate) list_error: Option<String>,
    /// The receiver whose fields are in the panel.
    of: ReceiverId,
    /// The fields of the other receivers.
    stored: BTreeMap<ReceiverId, Fields>,
    /// The ports that have a connection, with the name of their receiver.
    in_use: Vec<(String, String)>,
}

impl ConnectionPanel {
    /// A panel with the port list read now.
    pub(crate) fn new() -> ConnectionPanel {
        let auto_record_path = default_file_name_now();
        let mut panel = ConnectionPanel {
            ports: Vec::new(),
            path: String::new(),
            baud_text: SerialSettings::default().baud_rate.to_string(),
            record_path: auto_record_path.clone(),
            record_plain: auto_record_path.clone(),
            auto_record_path,
            receiver: None,
            list_error: None,
            of: ReceiverId::FIRST,
            stored: BTreeMap::new(),
            in_use: Vec::new(),
        };
        panel.refresh();
        panel
    }

    /// Reads the port list again. The path field is only set when it is empty.
    pub(crate) fn refresh(&mut self) {
        match available_ports() {
            Ok(ports) => {
                self.ports = ports;
                self.list_error = None;
            }
            Err(error) => {
                self.ports.clear();
                self.list_error = Some(format!("Cannot list the ports: {error}"));
            }
        }
        if self.path.is_empty()
            && let Some(port) = free_port(&self.ports, &self.in_use)
        {
            self.path = port;
        }
    }

    /// Notes which ports have a connection.
    pub(crate) fn set_in_use(&mut self, in_use: Vec<(String, String)>) {
        self.in_use = in_use;
    }

    /// Puts the fields of the receiver `id` in the panel and keeps those that it had.
    /// A receiver that the panel has not seen gets the first free u-blox port.
    /// `all`: the receivers of the list; the fields of others go.
    /// `receiver`: the name and number of the receiver `id`, which the default file
    /// name takes; `None` with one receiver.
    pub(crate) fn look_at(
        &mut self,
        id: ReceiverId,
        all: &[ReceiverId],
        receiver: Option<(&str, usize)>,
    ) {
        if id != self.of {
            let fields = self.stored.remove(&id).unwrap_or_else(|| {
                let record_path = default_file_name_now();
                Fields {
                    path: free_port(&self.ports, &self.in_use).unwrap_or_default(),
                    baud_text: SerialSettings::default().baud_rate.to_string(),
                    auto_record_path: record_path.clone(),
                    record_plain: record_path.clone(),
                    record_path,
                }
            });
            let old = Fields {
                path: std::mem::replace(&mut self.path, fields.path),
                baud_text: std::mem::replace(&mut self.baud_text, fields.baud_text),
                record_path: std::mem::replace(&mut self.record_path, fields.record_path),
                auto_record_path: std::mem::replace(
                    &mut self.auto_record_path,
                    fields.auto_record_path,
                ),
                record_plain: std::mem::replace(&mut self.record_plain, fields.record_plain),
            };
            self.stored.insert(self.of, old);
            self.of = id;
        }
        self.stored.retain(|id, _| all.contains(id));
        self.receiver = receiver.map(|(name, number)| (name.to_owned(), number));
        self.name_the_file();
    }

    /// Makes a new default name for the next recording, unless the user edited the
    /// field.
    pub(crate) fn refresh_record_path(&mut self) {
        self.record_plain = default_file_name_now();
        self.name_the_file();
    }

    /// Puts the default name with the receiver of now in the field, unless the user
    /// edited it.
    fn name_the_file(&mut self) {
        let receiver = self.receiver.as_ref();
        let receiver = receiver.map(|(name, number)| (name.as_str(), *number));
        let fresh = named_for(&self.record_plain, receiver);
        self.record_path = refreshed_record_path(&self.record_path, &self.auto_record_path, &fresh);
        self.auto_record_path = fresh;
    }

    /// The list of the ports, `width` wide. The left panel and the card at
    /// program start share it.
    pub(crate) fn port_list(&mut self, ui: &mut egui::Ui, width: f32) {
        egui::ComboBox::from_id_salt("port_list")
            .selected_text(if self.path.is_empty() {
                "(pick a port)"
            } else {
                self.path.as_str()
            })
            .width(width)
            .show_ui(ui, |ui| {
                for port in &self.ports {
                    let text = used_by(&self.in_use, port)
                        .map_or_else(|| port.clone(), |name| format!("{port} ({name})"));
                    ui.selectable_value(&mut self.path, port.clone(), text);
                }
            });
    }

    /// What **Connect** asks for with the port and the baud rate of the fields.
    pub(crate) fn connect_action(&self) -> Action {
        match parse_baud_rate(&self.baud_text) {
            Ok(baud_rate) if !self.path.trim().is_empty() => Action::Connect {
                path: self.path.trim().to_owned(),
                baud_rate,
            },
            Ok(_) => Action::Invalid("No port is selected".to_owned()),
            Err(text) => Action::Invalid(text),
        }
    }

    /// Draws the panel and returns what the user asked for.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, view: &ConnectionView) -> Option<Action> {
        let mut action = None;
        ui.label(format!("Connection of {}", view.name));
        ui.add_enabled_ui(!view.connected, |ui| {
            ui.label("Port");
            self.port_list(ui, FIELD_WIDTH);
            ui.add(egui::TextEdit::singleline(&mut self.path).desired_width(FIELD_WIDTH));
            if ui.button("Refresh").clicked() {
                self.refresh();
            }
            ui.label("Baud rate (UART adapters only)");
            ui.add(egui::TextEdit::singleline(&mut self.baud_text).desired_width(FIELD_WIDTH));
        });
        if view.connected {
            if ui.button("Disconnect").clicked() {
                action = Some(Action::Disconnect);
            }
        } else if ui.button("Connect").clicked() {
            action = Some(self.connect_action());
        }
        ui.separator();
        ui.heading("Recording");
        match &view.recording {
            Some(path) => {
                ui.label(format!("File: {}", path.display()));
                ui.label(format!("{} bytes written", view.recorded_bytes));
                if ui.button("Stop recording").clicked() {
                    action = Some(Action::StopRecording);
                }
            }
            None => {
                ui.label("File");
                ui.add_enabled(
                    view.connected,
                    egui::TextEdit::singleline(&mut self.record_path).desired_width(FIELD_WIDTH),
                );
                let start = ui.add_enabled(view.connected, egui::Button::new("Record"));
                if start.clicked() {
                    self.refresh_record_path();
                    let text = self.record_path.trim();
                    action = Some(if text.is_empty() {
                        Action::Invalid("No recording file name".to_owned())
                    } else {
                        Action::StartRecording(PathBuf::from(text))
                    });
                }
            }
        }
        if let Some(last) = &view.last {
            let name = solution_file::file_name(&last.path);
            let size = rinex::text::size(last.bytes);
            ui.label(format!("Last recording: {name}, {size}"));
            ui.horizontal(|ui| {
                if ui.button(OPEN_LAST_TEXT).clicked() {
                    action = Some(Action::OpenRecording(last.path.clone()));
                }
                if make_rinex_button(ui, view.busy) {
                    action = Some(Action::MakeRinex);
                }
            });
        }
        action
    }
}

#[cfg(test)]
impl ConnectionPanel {
    /// The text of the field of the recording file.
    #[cfg(debug_assertions)]
    pub(crate) fn record_field(&self) -> &str {
        &self.record_path
    }

    /// Puts `text` in that field, as the user does.
    #[cfg(debug_assertions)]
    pub(crate) fn edit_record_field(&mut self, text: &str) {
        text.clone_into(&mut self.record_path);
    }

    /// A panel with the port list of the caller and one fixed file name: it lists no
    /// port of this computer and reads no clock. The path field takes the preferred
    /// port of the list, as after a refresh.
    pub(crate) fn offline(ports: &[&str]) -> ConnectionPanel {
        let ports: Vec<String> = ports.iter().map(|port| (*port).to_owned()).collect();
        let path = preferred_port(&ports).map_or_else(String::new, |index| ports[index].clone());
        let record_file = "ubx_20260101_120000.ubx";
        ConnectionPanel {
            ports,
            path,
            ..ConnectionPanel::with_texts("", record_file)
        }
    }

    /// A panel with the one port and file name of the caller: it lists no port of
    /// this computer and reads no clock. The pictures of the guide use it.
    pub(crate) fn with_texts(port: &str, record_file: &str) -> ConnectionPanel {
        ConnectionPanel {
            ports: vec![port.to_owned()],
            path: port.to_owned(),
            baud_text: SerialSettings::default().baud_rate.to_string(),
            record_path: record_file.to_owned(),
            auto_record_path: record_file.to_owned(),
            record_plain: record_file.to_owned(),
            receiver: None,
            list_error: None,
            of: ReceiverId::FIRST,
            stored: BTreeMap::new(),
            in_use: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ports(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn usb_ports_are_preferred() {
        let list = ports(&[
            "/dev/cu.Bluetooth-Incoming-Port",
            "/dev/cu.usbmodem21301",
            "/dev/ttyACM0",
        ]);
        assert_eq!(preferred_port(&list), Some(1));
        assert_eq!(
            preferred_port(&ports(&["/dev/ttyS0", "/dev/ttyACM1"])),
            Some(1)
        );
        assert_eq!(preferred_port(&ports(&["COM3"])), None);
        assert_eq!(preferred_port(&[]), None);
    }

    #[test]
    fn record_path_is_refreshed_only_when_not_edited() {
        assert_eq!(
            refreshed_record_path("ubx_a.ubx", "ubx_a.ubx", "ubx_b.ubx"),
            "ubx_b.ubx"
        );
        assert_eq!(
            refreshed_record_path("mine.ubx", "ubx_a.ubx", "ubx_b.ubx"),
            "mine.ubx"
        );
        assert_eq!(refreshed_record_path("", "ubx_a.ubx", "ubx_b.ubx"), "");
    }

    #[test]
    fn baud_field_starts_with_the_library_default() {
        // `new` lists the ports but opens none.
        let panel = ConnectionPanel::new();
        let default = SerialSettings::default().baud_rate;
        assert_eq!(panel.baud_text, default.to_string());
        assert_eq!(parse_baud_rate(&panel.baud_text), Ok(default));
    }

    #[test]
    fn baud_rate_text() {
        assert_eq!(parse_baud_rate("38400"), Ok(38_400));
        assert_eq!(parse_baud_rate(" 115200 "), Ok(115_200));
        assert!(parse_baud_rate("0").is_err());
        assert!(parse_baud_rate("-1").is_err());
        assert!(parse_baud_rate("fast").is_err());
        assert!(parse_baud_rate("").is_err());
    }

    #[test]
    fn each_receiver_keeps_its_own_fields_until_it_is_removed() {
        let both = [ReceiverId::FIRST, ReceiverId::SECOND];
        let mut panel = ConnectionPanel::offline(&[]);
        let typed = |panel: &ConnectionPanel| {
            let texts = [&panel.path, &panel.baud_text, &panel.record_path];
            texts.map(String::clone)
        };
        let of_first = ["/dev/a", "9600", "a.ubx"].map(str::to_owned);
        [panel.path, panel.baud_text, panel.record_path] = of_first.clone();
        panel.look_at(ReceiverId::SECOND, &both, None);
        let [path, baud, record] = typed(&panel);
        let default = SerialSettings::default().baud_rate.to_string();
        assert_eq!((path, baud), (String::new(), default));
        assert!(record != "a.ubx", "{record}");
        panel.path = "/dev/b".to_owned();
        panel.look_at(ReceiverId::FIRST, &both, None);
        assert_eq!(typed(&panel), of_first);
        panel.look_at(ReceiverId::SECOND, &both, None);
        assert_eq!(panel.path, "/dev/b");
        panel.look_at(ReceiverId::FIRST, &[ReceiverId::FIRST], None);
        assert!(panel.stored.is_empty());
    }

    #[test]
    fn a_new_receiver_takes_the_first_port_that_is_free() {
        let both = [ReceiverId::FIRST, ReceiverId::SECOND];
        for (listed, wanted) in [
            (&["/dev/ttyACM0", "/dev/ttyACM1"][..], "/dev/ttyACM1"),
            (&["/dev/ttyACM0"][..], ""),
        ] {
            let mut panel = ConnectionPanel::offline(listed);
            panel.set_in_use(vec![("/dev/ttyACM0".to_owned(), "Rover".to_owned())]);
            panel.look_at(ReceiverId::SECOND, &both, None);
            assert_eq!(panel.path, wanted, "{listed:?}");
        }
    }
}
