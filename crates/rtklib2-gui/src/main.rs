//! The desktop program of rtklib2 for u-blox receivers.

#![forbid(unsafe_code)]

mod app;
mod compare;
mod config_model;
mod history;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "no view starts work in a thread")
)]
mod job;
mod layers;
mod live_spp;
mod map;
mod message;
#[cfg_attr(not(test), expect(dead_code, reason = "no view asks for map pictures"))]
mod net;
mod panels;
mod recorder;
#[cfg_attr(not(test), expect(dead_code, reason = "no view makes RINEX files"))]
mod rinex;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "no view draws a plot of a file")
)]
mod series;
mod session;
#[cfg_attr(not(test), expect(dead_code, reason = "no view opens a solution file"))]
mod solution_file;
mod track;

#[cfg(test)]
#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod common;
#[cfg(test)]
#[path = "../../rtklib2-formats/tests/convbin/mod.rs"]
mod convbin;

/// Title of the main window.
const WINDOW_TITLE: &str = "rtklib2 GUI";

fn version_only(args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    args.eq([std::ffi::OsString::from("--version")])
}

fn main() -> eframe::Result {
    if version_only(std::env::args_os().skip(1)) {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    eframe::run_native(
        WINDOW_TITLE,
        eframe::NativeOptions::default(),
        Box::new(|creation_context| Ok(Box::new(app::App::new(creation_context.egui_ctx.clone())))),
    )
}

#[cfg(test)]
mod tests {
    use super::version_only;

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
