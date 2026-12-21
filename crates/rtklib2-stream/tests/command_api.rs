//! Public receiver-command API. Byte oracles: `commands.txt`, section
//! "Receiver command files and stream shutdown", cases commands_text/commands_hex.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rtklib2_stream::Error;
use rtklib2_stream::command::{Command, CommandFile, parse_command_file, send_commands};
use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::server::{ServerConfig, StreamServer, StreamSpec};
use rtklib2_stream::stream::{ByteStream, StreamState};

const PAYLOAD: &[u8] = include_bytes!("../../../testdata/stream/commands/relay_payload.bin");
const CASES: [(&str, &str, &[u8]); 2] = [
    (
        "commands_text",
        include_str!("../../../testdata/stream/commands/oem4_raw_1hz.cmd"),
        include_bytes!("../../../testdata/reference/str2str_commands_text.bin"),
    ),
    (
        "commands_hex",
        include_str!("../../../testdata/stream/commands/lifecycle_hex.cmd"),
        include_bytes!("../../../testdata/reference/str2str_commands_hex.bin"),
    ),
];
const DEADLINE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Memory {
    bytes: Mutex<Vec<u8>>,
    closed: AtomicBool,
}
struct MemoryStream {
    memory: Arc<Memory>,
    input: VecDeque<u8>,
    stop_input: Option<StopInput>,
    release: Option<Arc<AtomicBool>>,
}
struct StopInput {
    ready: Arc<AtomicBool>,
    reads: Arc<AtomicUsize>,
    chunks: VecDeque<Vec<u8>>,
}
impl Drop for MemoryStream {
    fn drop(&mut self) {
        self.memory.closed.store(true, Ordering::SeqCst);
    }
}
impl ByteStream for MemoryStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if let Some(stop) = &mut self.stop_input
            && stop.ready.load(Ordering::SeqCst)
        {
            stop.reads.fetch_add(1, Ordering::SeqCst);
            self.input
                .extend(stop.chunks.pop_front().unwrap_or_default());
        }
        let count = buffer.len().min(self.input.len());
        for byte in &mut buffer[..count] {
            *byte = self.input.pop_front().unwrap();
        }
        Ok(count)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        assert!(
            !self.memory.closed.load(Ordering::SeqCst),
            "write after close"
        );
        self.memory.bytes.lock().unwrap().extend_from_slice(bytes);
        if !bytes.is_empty()
            && let Some(release) = &self.release
        {
            release.store(true, Ordering::SeqCst);
        }
        Ok(bytes.len())
    }
    fn state(&self) -> StreamState {
        StreamState::Connected
    }
}
fn memory_stream(input: &[u8]) -> (MemoryStream, Arc<Memory>) {
    let memory = Arc::new(Memory::default());
    (
        MemoryStream {
            memory: Arc::clone(&memory),
            input: input.iter().copied().collect(),
            stop_input: None,
            release: None,
        },
        memory,
    )
}

/// A caller-owned wrapper explicitly choosing the serial stop-read policy.
struct SerialPolicy(MemoryStream);
impl ByteStream for SerialPolicy {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.0.read(buffer)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.0.write(bytes)
    }
    fn state(&self) -> StreamState {
        self.0.state()
    }
    fn supports_serial_stop_read(&self) -> bool {
        true
    }
}
fn config() -> ServerConfig {
    let spec = |text, direction| StreamSpec::new(parse_stream(text, direction).unwrap().0);
    ServerConfig::new(
        spec("file://input", Direction::Input),
        vec![spec("file://output", Direction::Output)],
    )
}
fn start(mut config: ServerConfig, plan: CommandFile) -> (StreamServer, Arc<Memory>, Arc<Memory>) {
    config.commands = vec![None, Some(plan)];
    let (input, input_memory) = memory_stream(PAYLOAD);
    let (output, output_memory) = memory_stream(&[]);
    let server = StreamServer::start_streams(
        config,
        Box::new(input),
        vec![Box::new(output)],
        vec![None, None],
    )
    .unwrap();
    let before = Instant::now();
    while server.status().streams[1].bytes_written != PAYLOAD.len() as u64 {
        assert!(before.elapsed() < DEADLINE, "relay deadline");
        std::thread::sleep(Duration::from_millis(1));
    }
    (server, input_memory, output_memory)
}

// The bytes are the stored output of RTKLIB-EX. The count `command_bytes_written`
// is known difference KD-NR1 of the module documentation of
// `rtklib2_stream::server`: rule of rtklib2.
#[test]
fn command_lifecycle_matches_c_bytes() {
    for (name, text, expected) in CASES {
        let plan = parse_command_file(text).unwrap();
        let (server, input, output) = start(config(), plan);
        let status = server.stop();
        // First result assertion compares the stored whole C output.
        assert_eq!(*output.bytes.lock().unwrap(), expected, "{name}");
        assert_eq!(status.streams[1].bytes_written, PAYLOAD.len() as u64);
        assert_eq!(
            status.streams[1].command_bytes_written,
            (expected.len() - PAYLOAD.len()) as u64
        );
        assert_eq!(status.streams[1].command_bytes_dropped, 0);
        assert!(input.closed.load(Ordering::SeqCst));
        assert!(output.closed.load(Ordering::SeqCst));
    }
}

#[test]
fn command_sender_matches_same_c_artifacts() {
    for (name, text, expected) in CASES {
        let plan = parse_command_file(text).unwrap();
        let (mut output, memory) = memory_stream(&[]);
        let start = send_commands(&mut output, &plan.start);
        output.write(PAYLOAD).unwrap();
        let stop = send_commands(&mut output, &plan.stop);
        assert_eq!(*memory.bytes.lock().unwrap(), expected, "{name}");
        assert!(start.error.is_none());
        assert!(stop.error.is_none());
    }
}

// Stop commands run once: at the drop, or from a valid override; an invalid
// override sends none and gives an error.
#[test]
fn command_default_drop_and_fresh_override_send_once() {
    for mode in ["drop", "override", "invalid"] {
        let mut plan = CommandFile::default();
        plan.stop.push(Command::Text("OLD".into()));
        let (server, input, output) = start(config(), plan);
        match mode {
            "drop" => drop(server),
            "override" => {
                server
                    .stop_with_commands(vec![Vec::new(), vec![Command::Text("NEW".into())]])
                    .unwrap();
            }
            _ => {
                assert!(matches!(
                    server.stop_with_commands(Vec::new()),
                    Err(Error::CommandCount { .. })
                ));
            }
        }
        let mut expected = PAYLOAD.to_vec();
        match mode {
            "drop" => expected.extend_from_slice(b"OLD\r\n"),
            "override" => expected.extend_from_slice(b"NEW\r\n"),
            _ => {}
        }
        assert_eq!(*output.bytes.lock().unwrap(), expected, "{mode}");
        assert!(input.closed.load(Ordering::SeqCst));
        assert!(output.closed.load(Ordering::SeqCst));
    }
}

// Known difference KD-NR1 of the module documentation of `rtklib2_stream::server`:
// command bytes count in `command_bytes_written`, apart from `bytes_written`;
// RTKLIB-EX counts them with the data. Rule of rtklib2. The periodic command is
// sent at phase 0, as in RTKLIB-EX (source, read).
#[test]
fn command_periodic_through_public_caller_opened_streams() {
    let mut plan = CommandFile::default();
    plan.start.push(Command::Text("START".into()));
    plan.periodic
        .push((Command::Hex(vec![7]), Duration::from_secs(60)));
    plan.stop.push(Command::Text("STOP".into()));
    let (server, _, output) = start(config(), plan);
    let before = Instant::now();
    while server.status().streams[1].command_bytes_written < 8 {
        assert!(before.elapsed() < DEADLINE, "phase zero");
        std::thread::sleep(Duration::from_millis(1));
    }
    let status = server.stop();
    let bytes = output.bytes.lock().unwrap();
    assert!(bytes.starts_with(b"START\r\n"));
    assert!(bytes.ends_with(b"\x07STOP\r\n"));
    assert_eq!(status.streams[1].command_bytes_written, 14);
    assert_eq!(status.streams[1].bytes_written, PAYLOAD.len() as u64);
}

// Known difference KD-SV4 of the module documentation of `rtklib2_stream::server`:
// the serial stop reads are the rule of rtklib2.
#[test]
fn serial_stop_read_public_capability_and_configured_flow_control() {
    for (input_path, capable, waiting) in [
        ("serial://test", false, false),
        ("tcpcli://127.0.0.1:12345", true, false),
        ("file://input", true, true),
        ("", true, true),
    ] {
        // Supplied objects do all I/O; no configured transport is opened.
        let mut config = config();
        config.input.path = parse_stream(input_path, Direction::Input).unwrap().0;
        config.cycle = Duration::from_nanos(1);
        let mut plan = CommandFile::default();
        plan.stop.push(Command::Text("STOP".into()));
        config.commands = vec![Some(plan), None];
        let ready = Arc::new(AtomicBool::new(false));
        let reads = Arc::new(AtomicUsize::new(0));
        let (mut input, input_memory) = memory_stream(&[]);
        assert!(!input.supports_serial_stop_read());
        input.release = Some(Arc::clone(&ready));
        input.stop_input = Some(StopInput {
            ready,
            reads: Arc::clone(&reads),
            chunks: [b"ordinary".to_vec()].into(),
        });
        let input: Box<dyn ByteStream> = if capable {
            Box::new(SerialPolicy(input))
        } else {
            Box::new(input)
        };
        assert_eq!(input.supports_serial_stop_read(), capable);
        let (output, output_memory) = memory_stream(&[]);
        let server =
            StreamServer::start_streams(config, input, vec![Box::new(output)], vec![None, None])
                .unwrap();
        let status = server.stop();
        let expected = if waiting { &b""[..] } else { &b"ordinary"[..] };
        assert_eq!(
            *output_memory.bytes.lock().unwrap(),
            expected,
            "{input_path}"
        );
        assert_eq!(*input_memory.bytes.lock().unwrap(), b"STOP\r\n");
        assert_eq!(status.streams[0].command_bytes_written, 6);
        assert_eq!(status.streams[0].command_bytes_dropped, 0);
        assert_eq!(status.streams[0].bytes_read, expected.len() as u64);
        assert_eq!(status.streams[1].bytes_written, expected.len() as u64);
        assert_eq!(status.streams[1].dropped, 0);
        let polls = reads.load(Ordering::SeqCst);
        if waiting || !capable {
            assert_eq!(polls, usize::from(!waiting));
        } else {
            assert!((1..=2).contains(&polls));
        }
        assert!(input_memory.closed.load(Ordering::SeqCst));
        assert!(output_memory.closed.load(Ordering::SeqCst));
    }
}
