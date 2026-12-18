//! Receiver command files: start, stop and periodic sections.
//!
//! C source: `readcmd` in `app/consapp/str2str/str2str.c` lines 208-247,
//! `strsendcmd` in `src/stream.c` lines 3245-3292, and `periodic_cmd` in
//! `src/streamsvr.c` lines 457-484. Text writes append CR LF. HEX writes raw bytes.
//! WAIT caps at 3000 ms. BRATE changes the host port, then waits 500 ms, also on
//! nonserial streams. No receiver reply is decoded or awaited.
//!
//! # Known differences from C
//!
//! - KD-CM1: unsupported escapes, malformed numbers and incomplete hex words fail
//!   before sending a selected section. C ignores unknown escapes, generates UBX,
//!   STQ and NVS commands, and accepts numeric prefixes (`src/stream.c` lines
//!   3215 and 3263-3283). WAIT 0 takes no time; C on Windows sleeps 1 ms
//!   (`src/rtkcmn.c` lines 2072-2075).
//! - KD-CM2: a column-zero `@` separates sections even on the first line. CR-only
//!   lines also separate sections. C starts `line_start` at zero and uses `fgets`
//!   before sender splitting (`str2str.c` lines 216-230); a short CR-only file on
//!   POSIX can therefore send an inner `@` as text. LF, CRLF and CR CR LF work here.
//! - KD-CM3: serial baud changes apply in place, keeping frame, flow and timeouts,
//!   with no buffer discard. C closes and opens the port (`src/stream.c` lines
//!   3220-3237).
//! - KD-CM4: oversized sections, lines and HEX lists fail instead of sending a
//!   truncated prefix or overflowing C buffers: 4095 bytes per section, 1021 bytes
//!   per text payload, 1023 bytes per escape or periodic line, 256 HEX bytes
//!   (`str2str.c` lines 234-244; `src/rtklib.h` line 297; `src/stream.c` lines
//!   3203-3215, 3247-3256 and 3287; `src/streamsvr.c` lines 460-465).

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

// C buffer sizes, defaults and pauses: source cites in module doc.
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
            let taken = stream
                .write(&bytes)
                .inspect_err(|_| {
                    report.stream_failed = true;
                })?
                .min(bytes.len());
            report.bytes_written += taken as u64;
            report.bytes_dropped -= taken as u64;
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

