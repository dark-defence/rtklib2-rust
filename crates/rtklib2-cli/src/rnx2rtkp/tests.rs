//! Tests of the run itself: the stop, a writer that fails and signal handlers that
//! cannot be set. Expected lines: `testdata/reference/spp_gps_0759.pos`, the file of
//! the C program; the runs of the built program are in `tests/rnx2rtkp.rs`.

use super::*;
use std::path::PathBuf;

#[path = "../../tests/shared/temp_dir.rs"]
mod temp_dir;

use temp_dir::TempDir;

/// The count of epochs after which the stop flag is set.
const EPOCHS_BEFORE_STOP: usize = 5;

/// A file of the test data, as an absolute name.
fn data(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name);
    path.to_str().expect("UTF-8 path").to_owned()
}

/// The single point run of the GPS rover into `output` or standard output.
fn single_run(output: Option<&str>) -> Box<Config> {
    let mut args = vec!["-p".to_owned(), "0".to_owned()];
    args.extend(["-sys".to_owned(), "G".to_owned()]);
    args.extend([data("rinex/07590920.05o"), data("rinex/07590920.05n")]);
    if let Some(output) = output {
        args.extend(["-o".to_owned(), output.to_owned()]);
    }
    front(&args, &mut Vec::new()).expect("a run")
}

/// The solution lines of a `.pos` text.
fn solution_lines(text: &str) -> Vec<&str> {
    text.lines().filter(|line| !line.starts_with('%')).collect()
}

/// The words of time and Q of a solution line.
fn time_and_quality(line: &str) -> [&str; 3] {
    let words: Vec<&str> = line.split_whitespace().collect();
    [words[0], words[1], words[5]]
}

/// A stop after some epochs writes the lines of those epochs, the first ones of the
/// file of the whole run, and gives exit code 1.
#[test]
fn a_stop_keeps_the_solved_epochs_and_ends_with_exit_code_one() {
    let folder = TempDir::new("stop");
    let output = folder.file("out.pos").to_str().unwrap().to_owned();
    let flag = Arc::new(AtomicBool::new(false));
    let raised = Arc::clone(&flag);
    let mut listened = 0;
    let stop = Stop {
        flag,
        listen: &mut |_| {
            listened += 1;
            Ok(())
        },
        epoch: &mut |seen| {
            if seen == EPOCHS_BEFORE_STOP {
                raised.store(true, Ordering::SeqCst);
            }
        },
    };
    let mut messages = Vec::new();
    let code = execute(
        &single_run(Some(&output)),
        &mut Vec::new(),
        &mut messages,
        stop,
    );
    assert_eq!(code, EXIT_FAILURE);
    assert_eq!(listened, 1);
    assert_eq!(
        String::from_utf8(messages).unwrap(),
        format!("stopped: {EPOCHS_BEFORE_STOP} of 120 epochs\n")
    );
    let port = std::fs::read_to_string(&output).unwrap();
    let port = solution_lines(&port);
    let stored = std::fs::read_to_string(data("reference/spp_gps_0759.pos")).unwrap();
    let stored = solution_lines(&stored);
    assert_eq!(port.len(), EPOCHS_BEFORE_STOP);
    for (port, c) in port.iter().zip(&stored) {
        assert_eq!(time_and_quality(port), time_and_quality(c));
    }
}

/// A writer that takes no byte.
struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("no space"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_full_standard_output_is_an_error() {
    let stop = Stop {
        flag: Arc::default(),
        listen: &mut |_| Ok(()),
        epoch: &mut |_| {},
    };
    let mut messages = Vec::new();
    let code = execute(&single_run(None), &mut Full, &mut messages, stop);
    let messages = String::from_utf8(messages).unwrap();
    assert_eq!(code, EXIT_FAILURE, "{messages}");
    assert!(
        messages.starts_with("cannot write to standard output: "),
        "{messages}"
    );
}

/// The handlers are set before an output is made: when that fails, no file is made.
#[test]
fn signal_handlers_that_cannot_be_set_end_the_run_with_no_file() {
    let folder = TempDir::new("no-handler");
    let output = folder.file("out.pos").to_str().unwrap().to_owned();
    let stop = Stop {
        flag: Arc::default(),
        listen: &mut |_| Err(io::Error::other("refused")),
        epoch: &mut |_| {},
    };
    let mut messages = Vec::new();
    let code = execute(
        &single_run(Some(&output)),
        &mut Vec::new(),
        &mut messages,
        stop,
    );
    assert_eq!(code, EXIT_FAILURE);
    assert_eq!(
        String::from_utf8(messages).unwrap(),
        "signal handler error: refused\n"
    );
    assert!(!folder.file("out.pos").exists());
}
