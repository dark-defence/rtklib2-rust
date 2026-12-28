//! The desktop program of rtklib2 for u-blox receivers.

#![forbid(unsafe_code)]
// Without it, Windows opens a text window beside the window of the program. A test
// program keeps the text window, so that its results are shown.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod against;
mod app;
mod compare;
mod config_base;
mod config_model;
mod config_text;
mod corrections;
mod cursor;
mod estimate;
mod history;
mod icon;
mod intake;
mod job;
mod kml;
mod kmz;
mod known_point;
mod layers;
mod live_rtk;
mod live_spp;
mod map;
mod message;
mod model;
mod net;
mod ntrip_session;
mod open;
mod panels;
mod position;
mod receivers;
mod recorder;
mod recording;
mod recording_clock;
mod replay;
mod rinex;
mod satellites;
mod series;
mod session;
mod solution_file;
mod time_scale;
mod track;
mod xml_limits;

#[cfg(test)]
#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[cfg(test)]
#[path = "../../rtklib2-formats/tests/convbin/mod.rs"]
mod convbin;
#[cfg(test)]
#[path = "../../rtklib2-formats/tests/live_frames/mod.rs"]
mod live_frames;
#[cfg(test)]
#[path = "../../rtklib2-formats/tests/rtk_harness/mod.rs"]
mod rtk_harness;

use std::path::{Path, PathBuf};

/// Title of the main window.
const WINDOW_TITLE: &str = "rtklib2 GUI";

/// Name of the program for the Linux desktop. The desktop file of the Linux package
/// has the same name, so that the task bar shows the icon of the program.
const APP_ID: &str = "rtklib2-gui";

/// The files among the arguments: each argument
/// that does not start with `-`.
fn file_arguments(args: impl Iterator<Item = std::ffi::OsString>) -> Vec<PathBuf> {
    args.filter(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
        .map(Into::into)
        .collect()
}

fn version_only(args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    args.eq([std::ffi::OsString::from("--version")])
}

/// The home folder, when the program has to work there: it was started with no file
/// in the root folder of a disk, as macOS does for a start by the icon. A user
/// cannot write there, so a recording with a name without a folder would fail.
fn start_folder(files: &[PathBuf], folder: &Path, home: Option<PathBuf>) -> Option<PathBuf> {
    if !files.is_empty() || folder.parent().is_some() {
        return None;
    }
    home.filter(|path| !path.as_os_str().is_empty())
}

/// Moves to the folder of [`start_folder`]. When that fails, the program stays
/// where it is and starts as before.
fn leave_the_root_folder(files: &[PathBuf]) {
    let Ok(folder) = std::env::current_dir() else {
        return;
    };
    if let Some(home) = start_folder(files, &folder, std::env::home_dir())
        && let Err(error) = std::env::set_current_dir(&home)
    {
        eprintln!("the home folder cannot be used: {error}");
    }
}

/// The window options, with the icon.
fn options() -> eframe::NativeOptions {
    let icon = icon::window_icon();
    eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_icon(icon),
        ..eframe::NativeOptions::default()
    }
}

fn main() -> eframe::Result {
    if version_only(std::env::args_os().skip(1)) {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let files = file_arguments(std::env::args_os().skip(1));
    leave_the_root_folder(&files);
    eframe::run_native(
        WINDOW_TITLE,
        options(),
        Box::new(move |creation_context| {
            let ctx = creation_context.egui_ctx.clone();
            let pictures = map::pictures::Pictures::online(&ctx);
            let mut app = app::App::new(ctx, pictures);
            app.open(files);
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{file_arguments, options, start_folder, version_only};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_window_is_named_as_the_desktop_file() {
        assert_eq!(options().viewport.app_id.as_deref(), Some("rtklib2-gui"));
    }

    #[test]
    fn only_a_start_in_a_root_folder_without_a_file_moves_home() {
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let other = Path::new(root).join("data");
        let home = || Some(PathBuf::from("home"));
        let none: [PathBuf; 0] = [];
        let named = [PathBuf::from("run.pos")];
        let root = Path::new(root);
        assert_eq!(start_folder(&none, root, home()), home());
        assert_eq!(start_folder(&none, &other, home()), None);
        assert_eq!(start_folder(&named, root, home()), None);
        assert_eq!(start_folder(&none, root, None), None);
        assert_eq!(start_folder(&none, root, Some(PathBuf::new())), None);
    }

    #[test]
    fn the_window_gets_the_icon_of_its_system() {
        let icon = options().viewport.icon.expect("the window has an icon");
        assert!(!icon.is_empty());
        let side = if cfg!(target_os = "macos") { 512 } else { 256 };
        assert_eq!(icon.width, side);
    }

    #[test]
    fn each_argument_without_a_dash_is_a_file() {
        for (args, files) in [
            (vec![], vec![]),
            (vec!["--version"], vec![]),
            (vec!["a.pos"], vec!["a.pos"]),
            (vec!["a.pos", "b", "-x", "."], vec!["a.pos", "b", "."]),
        ] {
            let given = file_arguments(args.iter().map(Into::into));
            assert_eq!(given, files.iter().map(PathBuf::from).collect::<Vec<_>>());
        }
    }

    #[test]
    fn version_argument_is_standalone() {
        for (args, expected) in [
            (vec!["--version"], true),
            (vec![], false),
            (vec!["--version", "extra"], false),
            (vec!["other", "--version"], false),
        ] {
            assert_eq!(version_only(args.into_iter().map(Into::into)), expected);
        }
    }
}
