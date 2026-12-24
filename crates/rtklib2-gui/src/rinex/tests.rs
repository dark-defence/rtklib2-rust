//! Tests of the work that makes RINEX files. No window, no network and no receiver.
//! The expected files are the stored ones of `rtklib2 convbin` runs on the public log
//! (`testdata/reference/commands.txt`, "Public UBX log and convbin runs").

use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::Duration;

use super::*;
use crate::common;
use crate::convbin;
use crate::job::Job;

/// The public log, and the start of the names of its stored files.
const LOG: &str = "ubx_20080526.ubx";

/// Width of the program field of a header line.
const PROGRAM_WIDTH: usize = 20;

/// The text of an old file.
const OLD: &str = "old";

/// A folder of its own for one test, removed at the end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let path =
            std::env::temp_dir().join(format!("rtklib2-gui-rinex-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("folder");
        Temp(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.file(name);
        fs::write(&path, bytes).expect("test file");
        path
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.file(name)).expect("file")
    }

    /// The names in the folder, in order.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .expect("folder")
            .map(|entry| entry.expect("entry").file_name())
            .map(|name| name.into_string().expect("name text"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn log_bytes() -> Vec<u8> {
    common::read_bytes("raw/ubx_20080526.ubx")
}

fn version(version: Version) -> Choices {
    Choices {
        version,
        ..Choices::default()
    }
}

fn planned(path: &Path, choices: Choices) -> Plan {
    plan(path, choices).expect("a plan")
}

/// A folder with the public log and its plan.
fn with_log(name: &str, choices: Choices) -> (Temp, Plan) {
    let folder = Temp::new(name);
    let plan = planned(&folder.put(LOG, log_bytes()), choices);
    (folder, plan)
}

/// What a test does after a read of the recording: the number of the opening, from 0,
/// and the bytes read in it.
type Hook = Rc<dyn Fn(usize, u64) -> io::Result<()>>;

struct Hooked {
    file: File,
    pass: usize,
    at: u64,
    hook: Hook,
}

impl Read for Hooked {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buffer)?;
        self.at += count as u64;
        (self.hook)(self.pass, self.at)?;
        Ok(count)
    }
}

fn run_hooked(plan: &Plan, progress: &Progress, hook: Hook) -> Result<Made, Failure> {
    let opens = Cell::new(0);
    run_with(plan, progress, &move |path| {
        let pass = opens.replace(opens.get() + 1);
        Ok(Box::new(Hooked {
            file: File::open(path)?,
            pass,
            at: 0,
            hook: Rc::clone(&hook),
        }))
    })
}

fn made(plan: &Plan) -> Made {
    run(plan, &Progress::default()).expect("files")
}

fn message(result: Result<Made, Failure>) -> String {
    match result {
        Err(Failure::Message(message)) => message,
        other => panic!("no message: {other:?}"),
    }
}
