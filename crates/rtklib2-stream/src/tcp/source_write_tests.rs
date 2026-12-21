use super::*;
use std::collections::VecDeque;

struct ClockWriter {
    now: Instant,
    script: VecDeque<(Duration, std::io::Result<usize>)>,
    writes: Vec<usize>,
    timeouts: Vec<Duration>,
}

impl Write for ClockWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.writes.push(bytes.len());
        assert!(self.writes.len() < 10, "unbounded write loop");
        let (after, result) = self
            .script
            .pop_front()
            .expect("unexpected extra native write");
        self.now += after;
        result.map(|count| count.min(bytes.len()))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl TimedWrite for ClockWriter {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.timeouts.push(timeout);
        Ok(())
    }
    fn now(&self) -> Instant {
        self.now
    }
}

fn writer(script: Vec<(u64, std::io::Result<usize>)>) -> ClockWriter {
    ClockWriter {
        now: Instant::now(),
        script: script
            .into_iter()
            .map(|(ms, result)| (Duration::from_millis(ms), result))
            .collect(),
        writes: Vec::new(),
        timeouts: Vec::new(),
    }
}

// Known difference KD-NS3 of the module documentation of `crate::ntrip`: one bounded
// budget for each source write. This is the rule of rtklib2.
#[test]
fn ntrips_write_deadline_and_progress() {
    let mut writer = writer(vec![
        (30, Ok(WRITE_CHUNK)),
        (40, Err(ErrorKind::Interrupted.into())),
        (30, Ok(5)),
    ]);
    let (count, result) = write_counted(
        &mut writer,
        Duration::from_millis(100),
        &vec![0; 3 * WRITE_CHUNK],
    );
    assert_eq!(count, WRITE_CHUNK + 5);
    assert!(matches!(result, Err(Error::Io(error)) if error.kind() == ErrorKind::TimedOut));
    assert_eq!(writer.writes, [WRITE_CHUNK; 3]);
    assert_eq!(writer.timeouts, [100, 70, 30].map(Duration::from_millis));
    assert!(writer.script.is_empty());
}

// Known difference KD-NS3 of the module documentation of `crate::ntrip`: the accepted
// prefix is returned with the error. This is the rule of rtklib2.
#[test]
fn ntrips_write_error_prefix_empty_and_late_success() {
    for kind in [
        ErrorKind::WouldBlock,
        ErrorKind::TimedOut,
        ErrorKind::BrokenPipe,
    ] {
        let mut writer = writer(vec![(0, Ok(3)), (0, Err(kind.into()))]);
        let (count, result) = write_counted(&mut writer, Duration::from_millis(100), b"abcdefgh");
        assert_eq!(count, 3);
        let expected = if kind == ErrorKind::WouldBlock {
            ErrorKind::TimedOut
        } else {
            kind
        };
        assert!(matches!(result, Err(Error::Io(error)) if error.kind() == expected));
        assert_eq!(writer.writes, [8, 5]);
    }
    let mut zero = writer(vec![(0, Ok(2)), (0, Ok(0))]);
    let (count, result) = write_counted(&mut zero, Duration::from_millis(100), b"abcd");
    assert_eq!(count, 2);
    assert!(matches!(result, Err(Error::Io(error)) if error.kind() == ErrorKind::WriteZero));
    let mut empty = writer(Vec::new());
    assert!(
        write_counted(&mut empty, Duration::from_millis(100), &[])
            .1
            .is_ok()
    );
    assert!(empty.writes.is_empty() && empty.timeouts.is_empty());
    let mut late = writer(vec![(101, Ok(4))]);
    let (count, result) = write_counted(&mut late, Duration::from_millis(100), b"abcd");
    assert_eq!(count, 4);
    assert!(result.is_ok());
    for offset in [0, 1] {
        let mut expired = writer(Vec::new());
        let deadline = expired.now - Duration::from_millis(offset);
        assert!(write_before(&mut expired, deadline, b"x").is_err());
        assert!(expired.writes.is_empty() && expired.timeouts.is_empty());
    }
}

// Known difference KD-NS3 of the module documentation of `crate::ntrip`: no limit or 0
// gives a wait of 10 s. This is the rule of rtklib2.
#[test]
fn ntrips_none_and_zero_budget_is_ten_seconds() {
    for timeout in [None, Some(Duration::ZERO)] {
        let options = StreamOptions {
            timeout,
            ..StreamOptions::default()
        };
        let mut writer = writer(vec![(0, Ok(1))]);
        assert_eq!(write_counted(&mut writer, options.wait_limit(), b"x").0, 1);
        assert_eq!(writer.timeouts, [Duration::from_secs(10)]);
    }
}
