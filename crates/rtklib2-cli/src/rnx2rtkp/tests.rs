//! Tests of the run itself: the stop, a writer that fails and signal handlers that
//! cannot be set. Expected lines: `testdata/reference/spp_gps_0759.pos`, the file
//! of the C program; the runs of the built program are in `tests/rnx2rtkp.rs`.

use super::*;
use std::path::PathBuf;

use crate::temp_dir::TempDir;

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

/// A stop after some epochs writes the lines of those epochs, the first ones of
/// the file of the whole run, and gives exit code 1.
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

/// A combined run solves each epoch in two passes: the stop counts both, in the
/// first pass and in the second one. Such a run that is stopped has no solution.
#[test]
fn a_stop_of_a_combined_run_counts_both_passes_and_writes_no_solution() {
    let folder = TempDir::new("stop-combined");
    let output = folder.file("out.pos").to_str().unwrap().to_owned();
    let mut args = vec!["-c".to_owned(), "-o".to_owned(), output.clone()];
    args.extend(["-r", "-3978242.4", "3382841.2", "3649902.8"].map(str::to_owned));
    args.extend(
        ["07590920.05o", "30400920.05o", "07590920.05n"].map(|f| data(&format!("rinex/{f}"))),
    );
    let config = front(&args, &mut Vec::new()).expect("a run");
    // Without a stop the run has solutions.
    let stop = Stop {
        flag: Arc::default(),
        listen: &mut |_| Ok(()),
        epoch: &mut |_| {},
    };
    assert_eq!(execute(&config, &mut Vec::new(), &mut Vec::new(), stop), 0);
    let whole = std::fs::read_to_string(&output).unwrap();
    assert!(!solution_lines(&whole).is_empty(), "{whole}");
    // The rover file has 120 epochs; 130 calls end in the second pass.
    for calls in [EPOCHS_BEFORE_STOP, 130] {
        let flag = Arc::new(AtomicBool::new(false));
        let raised = Arc::clone(&flag);
        let stop = Stop {
            flag,
            listen: &mut |_| Ok(()),
            epoch: &mut |seen| {
                if seen == calls {
                    raised.store(true, Ordering::SeqCst);
                }
            },
        };
        let mut messages = Vec::new();
        let code = execute(&config, &mut Vec::new(), &mut messages, stop);
        assert_eq!(code, EXIT_FAILURE);
        assert_eq!(
            String::from_utf8(messages).unwrap(),
            format!("stopped: {calls} of 240 epochs\n")
        );
        let port = std::fs::read_to_string(&output).unwrap();
        assert!(port.starts_with("% program"), "{port}");
        assert_eq!(solution_lines(&port), Vec::<&str>::new());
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

/// The handlers are set before an output is made: when that fails, no file is
/// made.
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

/// The times of the position lines of a status file, one for each epoch.
fn status_times(text: &str) -> Vec<&str> {
    let positions = text.lines().filter(|line| line.starts_with("$POS,"));
    positions
        .map(|line| line.split(',').nth(2).expect("a time"))
        .collect()
}

/// A stopped run has in the status file the epochs that it has in the solution
/// file. A combined run has no solution then, and its status file has the epochs
/// that were solved, forward first.
#[test]
fn a_stop_keeps_the_status_lines_of_the_solved_epochs() {
    let folder = TempDir::new("stop-status");
    let relative =
        ["07590920.05o", "30400920.05o", "07590920.05n"].map(|name| data(&format!("rinex/{name}")));
    let base = ["-r", "-3978242.4", "3382841.2", "3649902.8"];
    for (name, options) in [
        ("forward", &[][..]),
        ("backward", &["-b"]),
        ("comb", &["-c"]),
    ] {
        let output = folder.file(name).to_str().unwrap().to_owned();
        let mut args: Vec<String> = options.iter().chain(&base).map(|a| a.to_string()).collect();
        args.extend(["-y", "2", "-o", &output].map(str::to_owned));
        args.extend(relative.clone());
        let config = front(&args, &mut Vec::new()).expect("a run");
        // The status text of the run that is stopped after `calls` epochs.
        let status = |calls: usize| {
            let flag = Arc::new(AtomicBool::new(false));
            let raised = Arc::clone(&flag);
            let stop = Stop {
                flag,
                listen: &mut |_| Ok(()),
                epoch: &mut |seen| {
                    if seen == calls {
                        raised.store(true, Ordering::SeqCst);
                    }
                },
            };
            execute(&config, &mut Vec::new(), &mut Vec::new(), stop);
            std::fs::read_to_string(format!("{output}.stat")).expect("status file")
        };
        let whole = status(usize::MAX);
        // The epochs after which the run is stopped. The rover file has 120
        // epochs, so 130 is in the second pass of a combined run.
        let stops: &[usize] = match name {
            "comb" => &[EPOCHS_BEFORE_STOP, 130],
            _ => &[EPOCHS_BEFORE_STOP],
        };
        for &calls in stops {
            let stopped = status(calls);
            assert!(whole.starts_with(&stopped), "{name}");
            assert_eq!(status_times(&stopped).len(), calls, "{name}");
            let solutions = std::fs::read_to_string(&output).expect("solution file");
            let times: Vec<&str> = solution_lines(&solutions)
                .into_iter()
                .map(|line| time_and_quality(line)[1])
                .collect();
            match name {
                "comb" => assert_eq!(times, Vec::<&str>::new(), "{name}"),
                _ => assert_eq!(status_times(&stopped), times, "{name}"),
            }
        }
    }
}

/// A stop in the first of two runs ends the call: the second output is not made.
/// The handlers are set once for all runs of a call.
#[test]
fn a_stop_ends_a_call_of_two_runs() {
    let folder = TempDir::new("stop-two-runs");
    let output = folder.file("%r.pos").to_str().unwrap().to_owned();
    let mut args = vec!["-p".to_owned(), "0".to_owned(), "-o".to_owned(), output];
    args.extend(["--rover", "0759 3040"].map(str::to_owned));
    args.extend([data("rinex/%r0920.05o"), data("rinex/07590920.05n")]);
    let config = front(&args, &mut Vec::new()).expect("a run");
    let first = folder.file("0759.pos");
    let second = folder.file("3040.pos");
    for calls in [EPOCHS_BEFORE_STOP, usize::MAX] {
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
                if seen == calls {
                    raised.store(true, Ordering::SeqCst);
                }
            },
        };
        let mut messages = Vec::new();
        let code = execute(&config, &mut Vec::new(), &mut messages, stop);
        let messages = String::from_utf8(messages).unwrap();
        assert_eq!(listened, 1);
        if calls == EPOCHS_BEFORE_STOP {
            assert_eq!(code, EXIT_FAILURE);
            assert_eq!(
                messages,
                format!(
                    "{}: stopped: {EPOCHS_BEFORE_STOP} of 120 epochs\n",
                    first.to_str().unwrap()
                )
            );
            assert!(!second.exists());
        } else {
            assert_eq!(code, 0, "{messages}");
            assert_eq!(messages.lines().count(), 2, "{messages}");
            assert!(second.exists());
        }
    }
}

/// A signal while the inputs of a run are read: no output is made or changed,
/// and no further run is started.
#[test]
fn a_stop_while_the_inputs_are_read_leaves_every_file() {
    let folder = TempDir::new("stop-reading");
    let output = folder.file("%r.pos").to_str().unwrap().to_owned();
    let mut args = vec!["-p".to_owned(), "0".to_owned(), "-o".to_owned(), output];
    args.extend(["--rover", "0759 3040"].map(str::to_owned));
    args.extend([data("rinex/%r0920.05o"), data("rinex/07590920.05n")]);
    let config = front(&args, &mut Vec::new()).expect("a run");
    let (first, second) = (folder.file("0759.pos"), folder.file("3040.pos"));
    std::fs::write(&first, "old").unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let stop = Stop {
        flag,
        listen: &mut |flag| {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        },
        epoch: &mut |_| {},
    };
    let mut messages = Vec::new();
    let code = execute(&config, &mut Vec::new(), &mut messages, stop);
    assert_eq!(code, EXIT_FAILURE);
    assert_eq!(
        String::from_utf8(messages).unwrap(),
        format!(
            "{}: stopped: 0 of 120 epochs; the file of an earlier call stays\n",
            first.to_str().unwrap()
        )
    );
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "old");
    assert!(!second.exists());
}

/// A messages writer that sets the stop flag at its first text.
struct StopAtText(Arc<AtomicBool>, Vec<u8>);

impl Write for StopAtText {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.store(true, Ordering::SeqCst);
        self.1.write(text)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A signal in a later run of a call ends it before that run makes a file. The
/// signal comes with the antenna note of the first run, which fails on its base,
/// and the note and the error name their output.
#[test]
fn a_stop_in_a_later_run_ends_the_call() {
    let folder = TempDir::new("stop-later");
    let name = |file: &str| folder.file(file).to_str().unwrap().to_owned();
    let base = std::fs::read_to_string(data("rinex/30400920.05o")).unwrap();
    let without: String = base
        .split_inclusive('\n')
        .filter(|line| !line.contains("APPROX POSITION XYZ"))
        .collect();
    std::fs::write(name("gone.obs"), without).unwrap();
    std::fs::write(name("here.obs"), base).unwrap();
    let conf = format!(
        "ant2-postype=rinexhead\nant1-anttype=NOSUCH\nfile-rcvantfile={}\n",
        data("antenna/igs14_cut.atx")
    );
    std::fs::write(name("o.conf"), conf).unwrap();
    let mut args = vec!["-k".to_owned(), name("o.conf"), "--base".to_owned()];
    args.extend(["gone here", "-o", &name("%b.pos")].map(str::to_owned));
    args.extend([data("rinex/07590920.05o"), name("%b.obs")]);
    args.push(data("rinex/07590920.05n"));
    let config = front(&args, &mut Vec::new()).expect("a run");
    let flag = Arc::new(AtomicBool::new(false));
    let mut messages = StopAtText(Arc::clone(&flag), Vec::new());
    let stop = Stop {
        flag,
        listen: &mut |_| Ok(()),
        epoch: &mut |_| {},
    };
    let code = execute(&config, &mut Vec::new(), &mut messages, stop);
    assert_eq!(code, EXIT_FAILURE);
    let (gone, here) = (name("gone.pos"), name("here.pos"));
    assert_eq!(
        String::from_utf8(messages.1).unwrap(),
        format!(
            "{gone}: rover: no calibration of NOSUCH: only the antenna delta is used\n\
             {gone}: {}: no position in the header\n\
             {here}: stopped: 0 of 120 epochs\n",
            name("gone.obs")
        )
    );
    assert!(!folder.file("gone.pos").exists() && !folder.file("here.pos").exists());
}

/// The run uses receiver antennas, so it prints the note of a receiver entry and no
/// note of a satellite entry of the same antenna file. The library keeps them all.
#[test]
fn only_the_notes_of_receiver_antennas_are_printed() {
    let line = |text: &str, label: &str| format!("{text:<60}{label}\n");
    let entry = |serial: &str, body: &str| {
        let name = format!("{:<20}{serial}", "ANTENNA");
        [
            line("", "START OF ANTENNA"),
            line(&name, "TYPE / SERIAL NO"),
            body.to_owned(),
            line("", "END OF ANTENNA"),
        ]
        .concat()
    };
    let grid = line("     0.0  14.0   5.0", "ZEN1 / ZEN2 / DZEN");
    let date = line("  2015    13     1     0     0    0.0000000", "VALID FROM");
    let number = line("     0.0  14.0     x", "ZEN1 / ZEN2 / DZEN");
    let text = [
        entry("G01", &grid),
        entry("G02", &date),
        entry("G03", &number),
        entry("", &number),
        // An entry with no end.
        entry("G04", "").replace(&line("", "END OF ANTENNA"), ""),
    ]
    .concat();
    let folder = TempDir::new("antenna-notes");
    let name = |file: &str| folder.file(file).to_str().unwrap().to_owned();
    let antennas = name("ant.atx");
    std::fs::write(&antennas, text).unwrap();
    let conf = format!("ant1-anttype=NOSUCH\nfile-rcvantfile={antennas}\n");
    std::fs::write(name("o.conf"), conf).unwrap();
    let (set, _) = read_options_file(name("o.conf")).unwrap();
    let mut messages = Vec::new();
    let file = setup::antenna_file(&set, &mut messages).unwrap().unwrap();
    assert_eq!(file.notes.len(), 5);
    let receiver: Vec<usize> = file
        .notes
        .iter()
        .filter(|note| !note.satellite)
        .map(|note| note.line)
        .collect();
    // The grid line of the fourth entry.
    assert_eq!(receiver, [15]);
    assert_eq!(
        String::from_utf8(messages).unwrap(),
        format!(
            "{antennas}: antenna entry left out at line 15: \
             a value is missing or not a number\n"
        )
    );
}
