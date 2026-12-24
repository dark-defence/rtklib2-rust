//! The desktop program of rtklib2 for u-blox receivers.

#![forbid(unsafe_code)]

mod app;
mod compare;
mod config_model;
mod config_text;
mod cursor;
#[cfg_attr(not(test), expect(dead_code, reason = "no view draws an estimate"))]
mod estimate;
mod history;
mod intake;
mod job;
mod kml;
mod kmz;
mod layers;
mod live_spp;
mod map;
mod message;
mod model;
mod net;
mod open;
mod panels;
mod position;
mod receivers;
mod recorder;
#[cfg_attr(not(test), expect(dead_code, reason = "no view opens a recording"))]
mod recording_clock;
#[cfg_attr(not(test), expect(dead_code, reason = "no view makes RINEX files"))]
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

/// Title of the main window.
const WINDOW_TITLE: &str = "rtklib2 GUI";

/// The files among the arguments: each argument
/// that does not start with `-`.
fn file_arguments(args: impl Iterator<Item = std::ffi::OsString>) -> Vec<std::path::PathBuf> {
    args.filter(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
        .map(Into::into)
        .collect()
}

fn version_only(args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    args.eq([std::ffi::OsString::from("--version")])
}

fn main() -> eframe::Result {
    if version_only(std::env::args_os().skip(1)) {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let files = file_arguments(std::env::args_os().skip(1));
    eframe::run_native(
        WINDOW_TITLE,
        eframe::NativeOptions::default(),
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
    use super::{file_arguments, version_only};

    #[test]
    fn each_argument_without_a_dash_is_a_file() {
        for (args, files) in [
            (vec![], vec![]),
            (vec!["--version"], vec![]),
            (vec!["a.pos"], vec!["a.pos"]),
            (vec!["a.pos", "b", "-x", "."], vec!["a.pos", "b", "."]),
        ] {
            let given = file_arguments(args.iter().map(Into::into));
            assert_eq!(
                given,
                files
                    .iter()
                    .map(std::path::PathBuf::from)
                    .collect::<Vec<_>>()
            );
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
