// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Receiver command files: start, stop and periodic sections.
//!
//! The command file and its sections are those of `str2str` of RTKLIB-EX (its
//! command reader, its command sender and its periodic command). Text writes
//! append CR LF. HEX writes raw bytes. WAIT caps at 3000 ms. BRATE changes the
//! host port, then waits 500 ms, also on nonserial streams. No receiver reply is
//! decoded or awaited.
//!
//! # Known differences from C
//!
//! - KD-CM1: unsupported escapes, malformed numbers and incomplete hex words fail
//!   before sending a selected section. RTKLIB-EX ignores unknown escapes,
//!   generates UBX, STQ and NVS commands, and accepts numeric prefixes. WAIT 0
//!   takes no time; RTKLIB-EX on Windows sleeps 1 ms. A BRATE rate outside the
//!   serial rate list and a zero byte in a line fail too. RTKLIB-EX takes the
//!   rate, closes the port and opens it again; the open fails for a rate outside
//!   its list and the stream stays failed. It keeps of each read of at most 80
//!   bytes only the text before a zero byte.
//! - KD-CM2: a column-zero `@` separates sections even on the first line. CR-only
//!   lines also separate sections. RTKLIB-EX starts its line start flag at zero
//!   and reads lines with a line reader before sender splitting; a short CR-only
//!   file on POSIX can therefore send an inner `@` as text. LF, CRLF and CR CR LF
//!   work here.
//! - KD-CM3: serial baud changes apply in place, keeping frame, flow and timeouts,
//!   with no buffer discard. RTKLIB-EX closes and opens the port.
//! - KD-CM4: oversized sections, lines and HEX lists fail instead of sending a
//!   truncated prefix or overflowing the buffers of RTKLIB-EX: 4095 bytes per
//!   section, 1021 bytes per text payload, 1023 bytes per escape or periodic
//!   line, 256 HEX bytes.

use std::time::Duration;

use crate::Error;
use crate::path::SERIAL_BAUD_RATES;
use crate::stream::ByteStream;

/// One action in a receiver command file.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Literal text payload, with CR LF appended at its write.
    Text(String),
    /// Pause; capped at 3000 ms, including caller-built values.
    Wait(Duration),
    /// Set a supported host baud rate, then pause 500 ms.
    Baudrate(u32),
    /// Raw bytes; empty bytes do not call `write`.
    Hex(Vec<u8>),
}

/// Parsed command sections. Build with `default()` or a parser, then set fields.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandFile {
    /// Actions before the first read.
    pub start: Vec<Command>,
    /// Actions before the streams close.
    pub stop: Vec<Command>,
    /// Actions and periods, evaluated by the input loop count.
    pub periodic: Vec<(Command, Duration)>,
}

/// Section selected by [`parse_command_section`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandSection {
    /// Before the first separator.
    Start,
    /// Between the first and second separators.
    Stop,
    /// Between the second and third separators.
    Periodic,
}

/// Result of a command batch. Counts exclude ordinary stream data.
#[non_exhaustive]
#[derive(Debug)]
pub struct CommandReport {
    pub(crate) stream_failed: bool,
    /// Command bytes taken by the stream.
    pub bytes_written: u64,
    /// Intended command bytes not taken, including remaining actions after error.
    pub bytes_dropped: u64,
    /// First error. A short write ends this batch without a retry.
    pub error: Option<Error>,
}

// Buffer sizes, defaults and pauses of RTKLIB-EX (see the module doc).
pub(crate) const MAX_TEXT: usize = 1021;
const MAX_LINE: usize = 1023;
const MAX_SECTION: usize = 4095;
const MAX_HEX: usize = 256;
const DEFAULT_PERIOD: Duration = Duration::from_millis(1000);
const DEFAULT_WAIT: Duration = Duration::from_millis(100);
pub(crate) const MAX_WAIT: Duration = Duration::from_millis(3000);
pub(crate) const BAUD_WAIT: Duration = Duration::from_millis(500);
const DEFAULT_BAUD: u32 = 115_200;

fn syntax(line: usize, reason: &'static str) -> Error {
    Error::CommandSyntax { line, reason }
}

/// Parse all sections, preserving physical line numbers in errors.
///
/// # Errors
/// [`Error::CommandSyntax`] for invalid selected commands (KD-CM1, KD-CM4).
pub fn parse_command_file(text: &str) -> Result<CommandFile, Error> {
    parse(text, None)
}

/// Parse only `section`; leave other fields empty and ignore their command syntax.
///
/// # Errors
/// [`Error::CommandSyntax`] for invalid selected commands (KD-CM1, KD-CM4).
pub fn parse_command_section(text: &str, section: CommandSection) -> Result<CommandFile, Error> {
    parse(text, Some(section))
}

fn parse(text: &str, selected: Option<CommandSection>) -> Result<CommandFile, Error> {
    let mut result = CommandFile::default();
    let mut section = 0usize;
    let mut size = 0usize;
    // Keep terminators for the section limit. Treat CRLF as one physical newline;
    // another CR in CRCRLF is an empty line.
    let mut lines = text.split_inclusive(['\r', '\n']).peekable();
    let mut number = 0;
    while let Some(raw) = lines.next() {
        number += 1;
        let mut bytes = raw.len();
        if raw.ends_with('\r') && lines.peek() == Some(&"\n") {
            lines.next();
            bytes += 1;
        }
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.starts_with('@') {
            section = section.saturating_add(1);
            size = 0;
            continue;
        }
        let kind = match section {
            0 => CommandSection::Start,
            1 => CommandSection::Stop,
            2 => CommandSection::Periodic,
            _ => continue,
        };
        if selected.is_some_and(|s| s != kind) {
            continue;
        }
        size = size.saturating_add(bytes);
        if size > MAX_SECTION {
            return Err(syntax(number, "section exceeds 4095 bytes"));
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.contains('\0') {
            return Err(syntax(number, "zero byte in command"));
        }
        if line.len() > MAX_LINE {
            return Err(syntax(number, "line exceeds 1023 bytes"));
        }
        let (body, period) = if kind == CommandSection::Periodic {
            periodic_line(line, number)?
        } else {
            (line, DEFAULT_PERIOD)
        };
        let Some(command) = parse_action(body, number)? else {
            continue;
        };
        match kind {
            CommandSection::Start => result.start.push(command),
            CommandSection::Stop => result.stop.push(command),
            CommandSection::Periodic => result.periodic.push((command, period)),
        }
    }
    Ok(result)
}

fn periodic_line(line: &str, number: usize) -> Result<(&str, Duration), Error> {
    let Some((body, suffix)) = line.rsplit_once('#') else {
        return Ok((line, DEFAULT_PERIOD));
    };
    let value = suffix.trim_start();
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    let period = if len == 0 {
        DEFAULT_PERIOD
    } else {
        let prefix = &value[..value.len() - digits.len() + len];
        let millis = prefix
            .parse::<i32>()
            .map_err(|_| syntax(number, "period overflow"))?;
        if millis <= 0 {
            DEFAULT_PERIOD
        } else {
            Duration::from_millis(millis as u64)
        }
    };
    Ok((body.trim_end_matches(' '), period))
}

fn parse_action(line: &str, number: usize) -> Result<Option<Command>, Error> {
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let command = if let Some(value) = line.strip_prefix("!WAIT") {
        let value = value.trim();
        let wait = if value.is_empty() {
            DEFAULT_WAIT
        } else {
            Duration::from_millis(
                value
                    .parse::<u64>()
                    .map_err(|_| syntax(number, "invalid WAIT"))?,
            )
        };
        Command::Wait(wait.min(MAX_WAIT))
    } else if let Some(value) = line.strip_prefix("!BRATE") {
        let value = value.trim();
        let rate = if value.is_empty() {
            DEFAULT_BAUD
        } else {
            value
                .parse::<u32>()
                .map_err(|_| syntax(number, "invalid BRATE"))?
        };
        if !SERIAL_BAUD_RATES.contains(&rate) {
            return Err(syntax(number, "unsupported BRATE"));
        }
        Command::Baudrate(rate)
    } else if let Some(value) = line.strip_prefix("!HEX") {
        let mut bytes = Vec::new();
        for word in value.split(' ').filter(|word| !word.is_empty()) {
            if bytes.len() == MAX_HEX {
                return Err(syntax(number, "HEX exceeds 256 words"));
            }
            let digits = word
                .strip_prefix("0x")
                .or_else(|| word.strip_prefix("0X"))
                .unwrap_or(word);
            if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(syntax(number, "invalid HEX word"));
            }
            bytes.push(
                u32::from_str_radix(digits, 16).map_err(|_| syntax(number, "HEX word overflow"))?
                    as u8,
            );
        }
        if bytes.is_empty() {
            return Ok(None);
        }
        Command::Hex(bytes)
    } else if line.starts_with('!') {
        return Err(syntax(number, "unsupported escape"));
    } else {
        if line.len() > MAX_TEXT {
            return Err(syntax(number, "text exceeds 1021 bytes"));
        }
        Command::Text(line.to_owned())
    };
    Ok(Some(command))
}

pub(crate) fn wire_bytes(commands: &[Command]) -> u64 {
    commands
        .iter()
        .map(|command| match command {
            Command::Text(text) => text.len() as u64 + 2,
            Command::Hex(bytes) => bytes.len() as u64,
            _ => 0,
        })
        .sum()
}

pub(crate) fn validate(commands: &[Command]) -> Result<(), Error> {
    for (index, command) in commands.iter().enumerate() {
        let reason = match command {
            Command::Text(text) if text.len() > MAX_TEXT => Some("text exceeds 1021 bytes"),
            Command::Hex(bytes) if bytes.len() > MAX_HEX => Some("HEX exceeds 256 bytes"),
            Command::Baudrate(rate) if !SERIAL_BAUD_RATES.contains(rate) => {
                Some("unsupported BRATE")
            }
            _ => None,
        };
        if let Some(reason) = reason {
            return Err(syntax(index + 1, reason));
        }
    }
    Ok(())
}

pub(crate) fn wait_budget(commands: &[Command]) -> Option<Duration> {
    commands.iter().try_fold(Duration::ZERO, |sum, command| {
        sum.checked_add(match command {
            Command::Wait(duration) => (*duration).min(MAX_WAIT),
            Command::Baudrate(_) => BAUD_WAIT,
            _ => Duration::ZERO,
        })
    })
}

/// Send a validated batch once per wire action, in order. Never retry a short write.
/// The stream's own write limits apply; this function adds no queue deadline.
///
/// # Errors
/// Returned in [`CommandReport::error`]: invalid typed actions, a native stream
/// error, or a short command write. Validation failure sends no action.
pub fn send_commands(stream: &mut dyn ByteStream, commands: &[Command]) -> CommandReport {
    execute(stream, commands, |duration| {
        std::thread::sleep(duration);
        Ok(())
    })
}

/// One execution owner. `wait(0)` checks cancellation before every action.
pub(crate) fn execute(
    stream: &mut dyn ByteStream,
    commands: &[Command],
    wait: impl FnMut(Duration) -> Result<(), Error>,
) -> CommandReport {
    let mut report = CommandReport::new(commands);
    execute_into(stream, commands, wait, &mut report);
    report
}

impl CommandReport {
    pub(crate) fn new(commands: &[Command]) -> Self {
        Self {
            stream_failed: false,
            bytes_written: 0,
            bytes_dropped: wire_bytes(commands),
            error: None,
        }
    }
}

/// Keep completed-action counts when a worker catches a native panic.
pub(crate) fn execute_into(
    stream: &mut dyn ByteStream,
    commands: &[Command],
    mut wait: impl FnMut(Duration) -> Result<(), Error>,
    report: &mut CommandReport,
) {
    if let Err(error) = validate(commands) {
        report.error = Some(error);
        return;
    }
    for command in commands {
        let result = (|| {
            wait(Duration::ZERO)?;
            let bytes = match command {
                Command::Wait(duration) => return wait((*duration).min(MAX_WAIT)),
                Command::Baudrate(rate) => {
                    stream.set_baud_rate(*rate).inspect_err(|_| {
                        report.stream_failed = true;
                    })?;
                    return wait(BAUD_WAIT);
                }
                Command::Text(text) => {
                    let mut bytes = text.as_bytes().to_vec();
                    bytes.extend_from_slice(b"\r\n");
                    bytes
                }
                Command::Hex(bytes) => bytes.clone(),
            };
            if bytes.is_empty() {
                return Ok(());
            }
            let taken = write_bytes(stream, &bytes, report)?;
            if taken != bytes.len() {
                return Err(Error::CommandExecution("short command write"));
            }
            Ok(())
        })();
        if let Err(error) = result {
            report.error = Some(error);
            break;
        }
    }
}

/// One native control write. Caller owns intended bytes and short-write policy.
pub(crate) fn write_bytes(
    stream: &mut dyn ByteStream,
    bytes: &[u8],
    report: &mut CommandReport,
) -> Result<usize, Error> {
    let taken = stream
        .write(bytes)
        .inspect_err(|_| report.stream_failed = true)?
        .min(bytes.len());
    report.bytes_written += taken as u64;
    report.bytes_dropped -= taken as u64;
    Ok(taken)
}

/// Overflow-free form of `(phase * cycle_ms) % period_ms == 0`.
pub(crate) fn due(phase: u128, cycle_ms: u128, period: Duration) -> bool {
    let modulus = period.as_millis().max(1);
    // Periods may be caller-built u64 seconds. Repeated doubling avoids overflow.
    let mut a = phase % modulus;
    let mut b = cycle_ms % modulus;
    let mut value = 0;
    while b != 0 {
        if b & 1 != 0 {
            value = (value + a) % modulus;
        }
        a = (a + a) % modulus;
        b >>= 1;
    }
    value == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::StreamState;

    #[derive(Default)]
    struct Writer {
        writes: Vec<Vec<u8>>,
        rates: Vec<u32>,
        take: Option<usize>,
        fail: bool,
    }
    impl ByteStream for Writer {
        fn read(&mut self, _: &mut [u8]) -> Result<usize, Error> {
            Ok(0)
        }
        fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
            self.writes.push(bytes.to_vec());
            if self.fail {
                return Err(std::io::Error::other("made-up failure").into());
            }
            Ok(self.take.unwrap_or(bytes.len()))
        }
        fn state(&self) -> StreamState {
            StreamState::Connected
        }
        fn set_baud_rate(&mut self, rate: u32) -> Result<(), Error> {
            self.rates.push(rate);
            Ok(())
        }
    }

    #[test]
    fn command_sections_newlines_comments_and_physical_lines() {
        // Portable grammar, including KD-CM2; CR-only has no RTKLIB-EX file oracle.
        for newline in ["\n", "\r", "\r\n", "\r\r\n"] {
            let text = [
                "# comment",
                "  TEXT # literal  ",
                "@ ignored",
                "STOP",
                "@",
                "P   # 15 trailing",
                "@",
                "!UNKNOWN",
            ]
            .join(newline);
            let parsed = parse_command_file(&text).unwrap();
            assert_eq!(parsed.start, [Command::Text("  TEXT # literal  ".into())]);
            assert_eq!(parsed.stop, [Command::Text("STOP".into())]);
            assert_eq!(
                parsed.periodic,
                [(Command::Text("P".into()), Duration::from_millis(15))]
            );
        }
        assert_eq!(
            parse_command_file("@\nSTOP").unwrap().stop,
            [Command::Text("STOP".into())]
        );
        assert!(parse_command_file("").unwrap().start.is_empty());
        let error =
            parse_command_section("!UNKNOWN\r\n@\r\n!WAIT -1", CommandSection::Stop).unwrap_err();
        assert!(matches!(
            error,
            Error::CommandSyntax {
                line: 3,
                reason: "invalid WAIT"
            }
        ));
        assert!(
            parse_command_section("!UNKNOWN\n@\nSTOP\n@\n!UNKNOWN", CommandSection::Stop).is_ok()
        );
    }

    // A malformed or too large number is an error: known difference KD-CM1 of the
    // module documentation of `crate::command`, the rule of rtklib2.
    #[test]
    fn command_wait_baud_hex_and_period_source_values() {
        // Defaults and caps of RTKLIB-EX (source, read); HEX takes the low byte of a
        // larger value.
        let parsed = parse_command_file("!WAIT\n!WAIT200\n!WAIT 3001\n!BRATE\n!BRATE9600\n!HEX 00 01 7f 80 ff 0x100 0X1ff 0100 000000ff").unwrap();
        assert_eq!(
            parsed.start,
            [
                Command::Wait(DEFAULT_WAIT),
                Command::Wait(Duration::from_millis(200)),
                Command::Wait(MAX_WAIT),
                Command::Baudrate(115200),
                Command::Baudrate(9600),
                Command::Hex(vec![0, 1, 127, 128, 255, 0, 255, 0, 255])
            ]
        );
        for (suffix, expected) in [
            ("", 1000),
            ("#", 1000),
            ("# no", 1000),
            ("# 0", 1000),
            ("# -15", 1000),
            ("# +15 extra", 15),
            ("# 15.5", 15),
        ] {
            let parsed = parse_command_file(&format!("#\n@\n@\nP {suffix}")).unwrap();
            assert_eq!(parsed.periodic[0].1, Duration::from_millis(expected));
        }
        assert_eq!(
            parse_command_file("@\n@\nP  ").unwrap().periodic[0].0,
            Command::Text("P  ".into())
        );
        assert!(parse_command_file("@\n@\nP# 2147483648").is_err());
    }

    // Checks known difference KD-CM1 of `rtklib2_stream::command`: an unsupported
    // escape or a malformed number is an error before any send. RTKLIB-EX ignores
    // unknown escapes and accepts numeric prefixes. This is the rule of rtklib2.
    #[test]
    fn command_invalid_escapes_tokens_and_numbers_hide_payload() {
        for text in [
            "!UNKNOWN secret",
            "!UBX CFG-MSG",
            "!STQ 1",
            "!NVS 1",
            "!WAIT -1",
            "!WAIT 1x",
            "!BRATE 0",
            "!BRATE x",
            "!HEX 12xz",
            "!HEX -1",
            "!HEX +1",
            "!HEX 0x",
            "!HEX 100000000",
            "!HEX ff\t01",
            "A\0B",
        ] {
            let error = parse_command_file(text).unwrap_err();
            assert!(
                matches!(error, Error::CommandSyntax { line: 1, .. }),
                "{text}"
            );
            assert!(!error.to_string().contains("secret"));
        }
        assert!(parse_command_file("!HEX   ").unwrap().start.is_empty());
        assert_eq!(
            parse_command_file("!HEXff").unwrap().start,
            [Command::Hex(vec![255])]
        );
    }

    // Known difference KD-CM4 of the module documentation of `crate::command`: a
    // section, a line or a HEX list over its limit is an error. This is the rule
    // of rtklib2.
    #[test]
    fn command_safe_limits_before_any_action() {
        assert!(parse_command_file(&"x".repeat(MAX_TEXT)).is_ok());
        assert!(parse_command_file(&"x".repeat(MAX_TEXT + 1)).is_err());
        assert!(parse_command_file(&format!("!HEX {}", "00 ".repeat(MAX_HEX))).is_ok());
        assert!(parse_command_file(&format!("!HEX {}", "00 ".repeat(MAX_HEX + 1))).is_err());
        assert!(parse_command_file(&format!("@\n@\nP#{}", " ".repeat(MAX_LINE))).is_err());
        let section = "#\n".repeat(MAX_SECTION / 2);
        assert!(parse_command_file(&section).is_ok());
        assert!(parse_command_file(&(section + "#\n")).is_err());
        let mut writer = Writer::default();
        for bad in [
            Command::Text("x".repeat(MAX_TEXT + 1)),
            Command::Hex(vec![0; MAX_HEX + 1]),
            Command::Baudrate(1),
        ] {
            let commands = [Command::Text("VALID".into()), bad];
            let report = send_commands(&mut writer, &commands);
            assert_eq!(report.bytes_written, 0);
            assert_eq!(report.bytes_dropped, wire_bytes(&commands));
            assert!(writer.writes.is_empty());
        }
    }

    // The baud change in place is known difference KD-CM3 of the module
    // documentation of `crate::command`: rule of rtklib2.
    #[test]
    fn command_sender_exact_writes_waits_baud_and_literal_text() {
        let mut writer = Writer::default();
        let commands = [
            Command::Text("!literal#".into()),
            Command::Wait(Duration::from_millis(200)),
            Command::Baudrate(9600),
            Command::Hex(vec![0, 128, 255]),
            Command::Hex(Vec::new()),
            Command::Wait(Duration::MAX),
        ];
        let mut waits = Vec::new();
        let report = execute(&mut writer, &commands, |duration| {
            waits.push(duration);
            Ok(())
        });
        assert_eq!(
            writer.writes,
            [b"!literal#\r\n".to_vec(), vec![0, 128, 255]]
        );
        assert_eq!(writer.rates, [9600]);
        assert_eq!(
            waits
                .into_iter()
                .filter(|time| !time.is_zero())
                .collect::<Vec<_>>(),
            [Duration::from_millis(200), BAUD_WAIT, MAX_WAIT]
        );
        assert_eq!(report.bytes_written, 14);
        assert_eq!(report.bytes_dropped, 0);
        assert!(report.error.is_none());
    }

    // The counts of written and dropped bytes of a report are the rule of this
    // crate.
    #[test]
    fn command_short_native_error_and_cancel_end_batch_once() {
        let commands = [Command::Text("A".into()), Command::Hex(vec![2, 3])];
        for (take, fail, written) in [(Some(1), false, 1), (None, true, 0)] {
            let mut writer = Writer {
                take,
                fail,
                ..Writer::default()
            };
            let report = send_commands(&mut writer, &commands);
            assert_eq!(report.bytes_written, written);
            assert_eq!(report.bytes_dropped, 5 - written);
            assert_eq!(writer.writes.len(), 1);
            assert!(report.error.is_some());
        }
        let mut writer = Writer::default();
        let report = execute(&mut writer, &commands, |_| {
            Err(Error::CommandExecution("cancelled"))
        });
        assert_eq!(report.bytes_dropped, 5);
        assert!(writer.writes.is_empty());
    }

    #[test]
    fn command_periodic_c_phase_rule_and_overflow() {
        // Arithmetic of the RTKLIB-EX source (read), not stored C timing output.
        let phases: Vec<_> = (0..=200)
            .filter(|phase| due(*phase, 10, DEFAULT_PERIOD))
            .collect();
        assert_eq!(phases, [0, 100, 200]);
        let phases: Vec<_> = (0..=7)
            .filter(|phase| due(*phase, 10, Duration::from_millis(15)))
            .collect();
        assert_eq!(phases, [0, 3, 6]);
        assert!(due(u128::MAX, u128::MAX, Duration::from_millis(15)));
    }
}
