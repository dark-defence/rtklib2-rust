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
