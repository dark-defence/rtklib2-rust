//! Recording of the raw byte stream of the receiver to a file.
//!
//! The file holds every byte that was read from the port, unchanged and in order. It
//! is a raw log that `convbin -r ubx` can read.

use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rtklib2_core::time::Time;

/// Start of the default file name.
const FILE_NAME_PREFIX: &str = "ubx_";

/// Extension of the default file name, with the dot.
const FILE_NAME_EXTENSION: &str = ".ubx";

/// File name when the system clock gives no usable time.
const FALLBACK_FILE_NAME: &str = "ubx_log.ubx";

/// The time at `unix_seconds` whole seconds after 1970-01-01 00:00:00 UTC.
///
/// Made with `Time::from_parts`: `Time` counts whole seconds since the same
/// origin, so the calendar functions of `Time` give the UTC date and clock time
/// of a system clock reading. `None` when the seconds do not fit `i64`.
pub(crate) fn time_from_unix_seconds(unix_seconds: u64) -> Option<Time> {
    i64::try_from(unix_seconds)
        .ok()
        .and_then(|secs| Time::from_parts(secs, 0.0).ok())
}

/// The default file name for the system clock now (UTC, second resolution). It is
/// [`FALLBACK_FILE_NAME`] when the clock gives no usable time.
pub(crate) fn default_file_name_now() -> String {
    utc_now().map_or_else(|| FALLBACK_FILE_NAME.to_owned(), default_file_name)
}

/// The time of the system clock in UTC, to the second; `None` when the clock gives no
/// usable time.
fn utc_now() -> Option<Time> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| time_from_unix_seconds(elapsed.as_secs()))
}

/// The time of the system clock in GPST, to the second; `None` when the clock gives no
/// usable time.
#[allow(dead_code, reason = "called when the window opens a caster connection")]
pub(crate) fn gpst_now() -> Option<Time> {
    utc_now().map(Time::utc_to_gps)
}

/// The default file name `ubx_YYYYMMDD_HHMMSS.ubx` for `time` (UTC).
pub(crate) fn default_file_name(time: Time) -> String {
    let calendar = time.to_calendar();
    format!(
        "{FILE_NAME_PREFIX}{:04.0}{:02.0}{:02.0}_{:02.0}{:02.0}{:02.0}{FILE_NAME_EXTENSION}",
        calendar.year(),
        calendar.month(),
        calendar.day(),
        calendar.hour(),
        calendar.minute(),
        calendar.second()
    )
}

/// The file name `plain` with the name of the receiver behind its stem.
/// `receiver` is its name and its number; `None` leaves the name as it is. Letters
/// and digits of ASCII, `-` and `_` of the name stay, each other character becomes
/// `_`; when nothing but `_` is left, the number stands for the name.
pub(crate) fn named_for(plain: &str, receiver: Option<(&str, usize)>) -> String {
    let Some((name, number)) = receiver else {
        return plain.to_owned();
    };
    let kept = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let mut part: String = name
        .chars()
        .map(|c| if kept(c) { c } else { '_' })
        .collect();
    if part.chars().all(|c| c == '_') {
        part = number.to_string();
    }
    let stem = plain.strip_suffix(FILE_NAME_EXTENSION).unwrap_or(plain);
    format!("{stem}_{part}{FILE_NAME_EXTENSION}")
}

/// Start of the file name of the corrections that stands for [`FILE_NAME_PREFIX`].
const CORRECTIONS_NAME_PREFIX: &str = "rtcm_";

/// Extension of the file of the corrections, with the dot.
const CORRECTIONS_EXTENSION: &str = ".rtcm3";

/// The file of the corrections that belongs to the recording `path`, in the same
/// folder: a leading `ubx_` of the name becomes `rtcm_` and the ending `.ubx` becomes
/// `.rtcm3`; a name with another ending gets `.rtcm3` behind it.
#[allow(dead_code, reason = "used by the recording of the corrections")]
pub(crate) fn corrections_name(path: &Path) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.to_path_buf();
    };
    // A name that is not Unicode stays as it is, with the extension behind it.
    let Some(name) = name.to_str() else {
        let mut whole = name.to_os_string();
        whole.push(CORRECTIONS_EXTENSION);
        return path.with_file_name(whole);
    };
    let (prefix, rest) = match name.strip_prefix(FILE_NAME_PREFIX) {
        Some(rest) => (CORRECTIONS_NAME_PREFIX, rest),
        None => ("", name),
    };
    let stem = rest.strip_suffix(FILE_NAME_EXTENSION).unwrap_or(rest);
    path.with_file_name(format!("{prefix}{stem}{CORRECTIONS_EXTENSION}"))
}

/// Writes the bytes of the stream to a sink.
pub(crate) struct Recorder {
    sink: Box<dyn Write + Send>,
    path: PathBuf,
    written: u64,
}

impl Recorder {
    /// Creates the file at `path` and records into it. An existing file is an error
    /// and stays as it is.
    pub(crate) fn create(path: &Path) -> io::Result<Recorder> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(Recorder::from_writer(
            Box::new(BufWriter::new(file)),
            path.to_path_buf(),
        ))
    }

    /// Records into `sink`; `path` is only the name that the program shows.
    pub(crate) fn from_writer(sink: Box<dyn Write + Send>, path: PathBuf) -> Recorder {
        Recorder {
            sink,
            path,
            written: 0,
        }
    }

    /// The path that the recorder shows to the user.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Number of bytes written so far.
    pub(crate) fn bytes_written(&self) -> u64 {
        self.written
    }

    /// Appends `bytes` to the file.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sink.write_all(bytes)?;
        self.written += bytes.len() as u64;
        Ok(())
    }

    /// Flushes the sink and returns the number of bytes written.
    pub(crate) fn finish(mut self) -> io::Result<u64> {
        self.sink.flush()?;
        Ok(self.written)
    }
}

/// A sink that keeps its bytes where a test can read them.
#[cfg(test)]
pub(crate) mod test_support {
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};

    /// Shared byte buffer that implements `Write`.
    #[derive(Clone, Default)]
    pub(crate) struct SharedSink(pub(crate) Arc<Mutex<Vec<u8>>>);

    impl Write for SharedSink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .map_err(|_| io::Error::other("poisoned"))?
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::SharedSink;
    use super::*;
    use rtklib2_core::time::CalendarFields;

    // Expected text: the date 2026-12-05 09:08:07 written by hand as
    // year 2026, month 12, day 05, hour 09, minute 08, second 07.
    #[test]
    fn default_name_of_a_known_time() {
        let time =
            Time::from_calendar(CalendarFields::from_raw([2026.0, 12.0, 5.0, 9.0, 8.0, 7.0]))
                .unwrap();
        assert_eq!(default_file_name(time), "ubx_20261205_090807.ubx");
    }

    // Known fact: the Unix time 1_000_000_000 is 2001-09-09 01:46:40 UTC; the Unix
    // time 0 is 1970-01-01 00:00:00 UTC.
    #[test]
    fn unix_seconds_give_utc_names() {
        assert_eq!(
            default_file_name(time_from_unix_seconds(0).unwrap()),
            "ubx_19700101_000000.ubx"
        );
        assert_eq!(
            default_file_name(time_from_unix_seconds(1_000_000_000).unwrap()),
            "ubx_20010909_014640.ubx"
        );
    }

    // The last name has no letter or digit of ASCII, so the number stands for it.
    #[test]
    fn a_name_of_a_receiver_stands_behind_the_date() {
        let plain = "ubx_20260101_120000.ubx";
        assert_eq!(named_for(plain, None), plain);
        for (name, part) in [
            ("Rover", "Rover"),
            ("Base 2", "Base_2"),
            ("a-b_c", "a-b_c"),
            ("x/..\\y", "x____y"),
            ("\u{411}\u{430}\u{437}\u{430}", "3"),
        ] {
            let expected = format!("ubx_20260101_120000_{part}.ubx");
            assert_eq!(named_for(plain, Some((name, 3))), expected);
        }
    }

    // Names written by hand: with the name of a receiver, a name of the user, no ending,
    // another ending.
    #[test]
    fn the_file_of_the_corrections_stands_beside_the_recording() {
        for (given, expected) in [
            (
                "ubx_20260101_120000_Rover.ubx",
                "rtcm_20260101_120000_Rover.rtcm3",
            ),
            ("ubx_20260101_120000.ubx", "rtcm_20260101_120000.rtcm3"),
            ("mine.ubx", "mine.rtcm3"),
            ("log", "log.rtcm3"),
            ("ubx_log", "rtcm_log.rtcm3"),
            ("log.bin", "log.bin.rtcm3"),
        ] {
            let folder = Path::new("a").join("ubx_b.ubx");
            assert_eq!(
                corrections_name(&folder.join(given)),
                folder.join(expected),
                "{given}"
            );
        }
    }

    // Two recordings that start in the same second.
    #[test]
    fn two_receivers_record_into_two_files_in_one_second() {
        let plain = format!("rtklib2_gui_two_{}.ubx", std::process::id());
        let paths = [("Rover", 1), ("Base", 2)]
            .map(|one| std::env::temp_dir().join(named_for(&plain, Some(one))));
        let made = paths.each_ref().map(|path| Recorder::create(path).is_ok());
        for path in &paths {
            let _ = std::fs::remove_file(path);
        }
        assert_eq!(made, [true, true]);
    }

    #[test]
    fn file_holds_exactly_the_bytes_in_order_after_stop() {
        let sink = SharedSink::default();
        let mut recorder = Recorder::from_writer(Box::new(sink.clone()), PathBuf::from("x"));
        let mut expected = Vec::new();
        for piece in [&[0xb5u8, 0x62][..], &[], &[0x0a, 0x04, 0x00], &[0xff; 300]] {
            recorder.write(piece).unwrap();
            expected.extend_from_slice(piece);
        }
        assert_eq!(recorder.bytes_written(), expected.len() as u64);
        assert_eq!(recorder.finish().unwrap(), expected.len() as u64);
        assert_eq!(*sink.0.lock().unwrap(), expected);
    }

    #[test]
    fn real_file_holds_the_bytes_after_finish() {
        let path = std::env::temp_dir().join(format!(
            "rtklib2_gui_recorder_test_{}.ubx",
            std::process::id()
        ));
        let mut recorder = Recorder::create(&path).unwrap();
        recorder.write(b"abc").unwrap();
        recorder.write(&[0, 1, 2]).unwrap();
        assert_eq!(recorder.path(), path.as_path());
        recorder.finish().unwrap();
        let content = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(content, b"abc\x00\x01\x02");
    }

    #[test]
    fn existing_file_is_not_overwritten() {
        let path = std::env::temp_dir().join(format!(
            "rtklib2_gui_recorder_existing_{}.ubx",
            std::process::id()
        ));
        std::fs::write(&path, b"old bytes").unwrap();
        let result = Recorder::create(&path);
        let content = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            result.err().map(|e| e.kind()),
            Some(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(content, b"old bytes");
    }

    #[test]
    fn create_in_a_missing_folder_is_an_error() {
        let path = std::env::temp_dir()
            .join("rtklib2_gui_missing_folder_for_test")
            .join("x.ubx");
        assert!(Recorder::create(&path).is_err());
    }
}
