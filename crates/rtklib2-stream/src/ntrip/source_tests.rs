use super::*;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

// Some tests check a rule of rtklib2 from the module documentation of
// `crate::ntrip`: KD-NS1 (refusal and status text), KD-NS2 (answer cleared at a
// disconnect), KD-NS3 (one write budget, the accepted prefix) and KD-NS4 (probe of
// a close). A test of the answer size also uses KD-NC9.

/// Scripted native boundary; time and I/O results are explicit policy inputs.
pub(crate) struct Script {
    pub now: Instant,
    pub socket: bool,
    pub eof: bool,
    pub fail_connect: bool,
    pub prepare_advance: Duration,
    pub prepare_calls: usize,
    pub incoming: VecDeque<Vec<u8>>,
    pub takes: VecDeque<(usize, bool)>,
    pub writes: Vec<Vec<u8>>,
    pub attempts: usize,
    pub probes: usize,
    pub reads: usize,
    message: Option<String>,
}

struct ScriptedTransport {
    script: Arc<Mutex<Script>>,
    reconnect: Reconnect,
}

impl ByteStream for ScriptedTransport {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, Error> {
        panic!("source used the reconnecting GET read");
    }
    fn write(&mut self, _: &[u8]) -> Result<usize, Error> {
        panic!("source used the no-wait GET write");
    }
    fn state(&self) -> StreamState {
        if self.connected() {
            StreamState::Connected
        } else {
            StreamState::Waiting
        }
    }
    fn message(&self) -> Option<String> {
        self.script.lock().unwrap().message.clone()
    }
}

impl Transport for ScriptedTransport {
    fn connected(&self) -> bool {
        self.script.lock().unwrap().socket
    }
    fn prepare(&mut self) -> bool {
        let mut s = self.script.lock().unwrap();
        s.prepare_calls += 1;
        let after = s.prepare_advance;
        s.now += after;
        if s.socket {
            if self.reconnect.inactive(s.now) {
                s.socket = false;
                s.message = Some("timeout".into());
                self.reconnect.disconnected(s.now);
                return false;
            }
            return true;
        }
        if !self.reconnect.may_connect(s.now) {
            return false;
        }
        s.attempts += 1;
        if std::mem::take(&mut s.fail_connect) {
            s.message = Some("connect error".into());
            return false;
        }
        s.socket = true;
        self.reconnect.connected(s.now);
        true
    }
    fn read_now(&mut self, buffer: &mut [u8], peek: bool) -> usize {
        let mut s = self.script.lock().unwrap();
        if peek {
            s.probes += 1;
        } else {
            s.reads += 1;
        }
        let result = if buffer.is_empty() {
            Ok(0)
        } else if let Some(bytes) = s.incoming.front_mut() {
            let n = buffer.len().min(bytes.len());
            buffer[..n].copy_from_slice(&bytes[..n]);
            if !peek {
                bytes.drain(..n);
                if bytes.is_empty() {
                    s.incoming.pop_front();
                }
            }
            Ok(n)
        } else if s.eof {
            Ok(0)
        } else {
            Err(std::io::ErrorKind::WouldBlock.into())
        };
        match map_read_result(buffer.len(), result, DISCONNECTED) {
            Ok(n) => {
                if !peek {
                    self.reconnect.moved(n, s.now);
                }
                n
            }
            Err(_) => {
                s.socket = false;
                s.message = Some(DISCONNECTED.into());
                self.reconnect.disconnected(s.now);
                0
            }
        }
    }
    fn write_bounded(&mut self, bytes: &[u8]) -> usize {
        if bytes.is_empty() {
            return 0;
        }
        let mut s = self.script.lock().unwrap();
        let (n, close) = s.takes.pop_front().unwrap_or((bytes.len(), false));
        let n = n.min(bytes.len());
        s.writes.push(bytes[..n].to_vec());
        self.reconnect.moved(n, s.now);
        if close {
            s.socket = false;
            s.message = Some("send error".into());
            self.reconnect.disconnected(s.now);
        }
        n
    }
    fn disconnect(&mut self, message: String) {
        let mut s = self.script.lock().unwrap();
        s.socket = false;
        s.message = Some(message);
        self.reconnect.disconnected(s.now);
    }
    fn set_message(&mut self, message: String) {
        self.script.lock().unwrap().message = Some(message);
    }
    fn reconnect(&mut self) -> &mut Reconnect {
        &mut self.reconnect
    }
    fn now(&self) -> Instant {
        self.script.lock().unwrap().now
    }
}

fn core() -> (StreamCore<ScriptedTransport>, Arc<Mutex<Script>>) {
    let script = Arc::new(Mutex::new(Script {
        now: Instant::now(),
        socket: false,
        eof: false,
        fail_connect: false,
        prepare_advance: Duration::ZERO,
        prepare_calls: 0,
        incoming: VecDeque::new(),
        takes: VecDeque::new(),
        writes: Vec::new(),
        attempts: 0,
        probes: 0,
        reads: 0,
        message: None,
    }));
    let options = StreamOptions {
        reconnect: Duration::from_millis(50),
        timeout: None,
        ..StreamOptions::default()
    };
    let tcp = ScriptedTransport {
        script: Arc::clone(&script),
        reconnect: Reconnect::new(&options),
    };
    let stream = StreamCore {
        tcp,
        request: include_bytes!("../../../../testdata/reference/str2str_ntrips_request_b.txt")
            .to_vec(),
        tcp_host: "127.0.0.1".into(),
        mountpoint: "MOUNT".into(),
        password: Some(String::new()),
        phase: Phase::Request,
        buffer: Vec::new(),
        saved: Vec::new(),
        refused: false,
        activity: Activity::default(),
    };
    (stream, script)
}

pub(crate) fn scripted_source() -> (Box<dyn ByteStream>, Arc<Mutex<Script>>) {
    let (source, script) = core();
    (Box::new(source), script)
}

fn advance(script: &Arc<Mutex<Script>>) {
    script.lock().unwrap().now += Duration::from_millis(50);
}

#[test]
fn ntrips_answer_fragments_tail_and_no_pre_ok_replay() {
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"prefix O".to_vec());
    assert_eq!(source.write(b"LOST").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    assert_eq!(source.write(b"LOST AGAIN").unwrap(), 0);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"K\r\nabcdef".to_vec());
    let mut bytes = [0; 2];
    assert_eq!(source.read(&mut bytes).unwrap(), 2);
    assert_eq!(&bytes, b"ab");
    script.lock().unwrap().incoming.push_back(b"later".to_vec());
    assert_eq!(source.write(b"NEW").unwrap(), 3);
    let mut got = Vec::new();
    for _ in 0..5 {
        let n = source.read(&mut bytes).unwrap();
        got.extend_from_slice(&bytes[..n]);
    }
    assert_eq!(got, b"cdeflater");
    let s = script.lock().unwrap();
    assert_eq!(s.writes.len(), 2);
    assert_eq!(s.writes[1], b"NEW");
}

// Checks known difference KD-NS1 of `rtklib2_stream::ntrip`: a refusal gives the
// state `Error` until the next retry. RTKLIB-EX resets the state to 0. Rule of
// rtklib2.
#[test]
fn ntrips_refusal_retry_boundary_and_failed_connect_clear_error() {
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"ERROR - Bad Password\r\n".to_vec());
    assert_eq!(source.write(b"A").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Error);
    assert_eq!(source.message().as_deref(), Some("ERROR - Bad Password"));
    {
        let mut s = script.lock().unwrap();
        s.now += Duration::from_millis(49);
        // A second time observation would cross the retry boundary.
        s.prepare_advance = Duration::from_millis(1);
    }
    assert_eq!(source.write(b"B").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Error);
    assert_eq!(script.lock().unwrap().attempts, 1);
    assert_eq!(script.lock().unwrap().prepare_calls, 1);
    {
        let mut s = script.lock().unwrap();
        s.prepare_advance = Duration::ZERO;
        s.now += Duration::from_millis(1);
        s.fail_connect = true;
    }
    assert_eq!(source.write(b"C").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    assert_eq!(script.lock().unwrap().attempts, 2);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    assert_eq!(source.write(b"D").unwrap(), 1);
    let s = script.lock().unwrap();
    assert_eq!(s.writes.len(), 3);
    assert_eq!(s.writes[0], s.writes[1]);
    assert_eq!(s.writes[2], b"D");
}

// In the blocks with a ready answer, the state `Waiting` after the close is known
// difference KD-NC8 of `rtklib2_stream::ntrip`, and a write that sees the close
// first and sends nothing is known difference KD-NS4: RTKLIB-EX shows the state 2
// until its next call and does not read the return side in a write after the
// answer. Before the answer RTKLIB-EX reads the return side in a write too, and
// gives the same values.
#[test]
fn ntrips_close_in_read_and_write_and_before_ok() {
    for ready in [false, true] {
        for write_only in [false, true] {
            let (mut source, script) = core();
            if ready {
                script
                    .lock()
                    .unwrap()
                    .incoming
                    .push_back(b"OK\r\n".to_vec());
            }
            source.write(&[]).unwrap();
            assert_eq!(
                source.state(),
                if ready {
                    StreamState::Connected
                } else {
                    StreamState::Waiting
                }
            );
            if ready {
                assert_eq!(source.read(&mut []).unwrap(), 0);
                assert_eq!(source.read(&mut [0; 3]).unwrap(), 0);
                assert_eq!(source.state(), StreamState::Connected);
            }
            script.lock().unwrap().eof = true;
            let calls = script.lock().unwrap().writes.len();
            let n = if write_only {
                source.write(b"MUST NOT SEND").unwrap()
            } else {
                source.read(&mut [0; 3]).unwrap()
            };
            assert_eq!(n, 0);
            assert_eq!(source.state(), StreamState::Waiting);
            assert_eq!(source.message().as_deref(), Some(DISCONNECTED));
            assert_eq!(script.lock().unwrap().writes.len(), calls);
        }
    }
}

// Checks known difference KD-NS2 of `rtklib2_stream::ntrip`: an incomplete answer
// is cleared at a disconnect. RTKLIB-EX does not clear it. Rule of rtklib2.
#[test]
fn ntrips_new_connection_clears_answer_and_sends_fresh_request() {
    let (mut source, script) = core();
    script.lock().unwrap().incoming.push_back(b"O".to_vec());
    source.write(b"A").unwrap();
    script.lock().unwrap().eof = true;
    source.write(b"B").unwrap();
    assert!(source.buffer.is_empty());
    advance(&script);
    {
        let mut s = script.lock().unwrap();
        s.eof = false;
        s.incoming.push_back(b"K\r\n".to_vec());
    }
    assert_eq!(source.write(b"C").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    assert_eq!(source.write(b"D").unwrap(), 1);
    let s = script.lock().unwrap();
    assert_eq!(s.writes[0], s.writes[1]);
    assert_eq!(s.writes[2], b"D");
}

// Known difference KD-NS3 of `rtklib2_stream::ntrip`: a request or a data block
// that the socket takes only in part closes the connection, and the stream connects
// again with a new request. RTKLIB-EX keeps the connection: it sends the whole
// request again on it, and it gives the accepted count of a data block with no
// close. The accepted count of the data block is the same.
#[test]
fn ntrips_partial_request_and_data_close_without_replay() {
    let (mut source, script) = core();
    script.lock().unwrap().takes.push_back((3, true));
    assert_eq!(source.write(b"A").unwrap(), 0);
    assert_eq!(source.phase, Phase::Request);
    assert!(!script.lock().unwrap().socket);
    assert_eq!(script.lock().unwrap().writes[0], b"SOU");
    assert_eq!(source.write(b"B").unwrap(), 0);
    assert_eq!(script.lock().unwrap().writes.len(), 1);
    advance(&script);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    source.write(&[]).unwrap();
    script.lock().unwrap().takes.push_back((2, true));
    assert_eq!(source.write(b"CDEF").unwrap(), 2);
    assert_eq!(source.state(), StreamState::Waiting);
    advance(&script);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    assert_eq!(source.write(b"NEW").unwrap(), 3);
    let s = script.lock().unwrap();
    assert_eq!(s.writes.len(), 5);
    assert_eq!(s.writes[1], s.writes[3]);
    assert_eq!(s.writes[2], b"CD");
    assert_eq!(s.writes[4], b"NEW");
}

// Checks known difference KD-NS2 of `rtklib2_stream::ntrip`: with a saved tail, a
// new handshake consumes only through OK, so write-only reconnects do not grow the
// tail. This is the rule of rtklib2.
#[test]
fn ntrips_saved_tail_bounded_through_write_only_reconnects() {
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\nOLD".to_vec());
    source.write(&[]).unwrap();
    for _ in 0..8 {
        script.lock().unwrap().takes.push_back((0, true));
        source.write(b"X").unwrap();
        assert_eq!(source.saved, b"OLD");
        advance(&script);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"ERROR - ignored\r\nOK\r\n".to_vec());
        assert_eq!(source.write(b"NEW").unwrap(), 3);
        assert_eq!(source.saved, b"OLD");
        assert!(source.buffer.is_empty());
    }
    script.lock().unwrap().takes.push_back((0, true));
    source.write(b"X").unwrap();
    advance(&script);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"ERROR - ignored\r\nOK\r\nLATER".to_vec());
    assert_eq!(source.write(b"NEW").unwrap(), 3);
    assert!(source.buffer.is_empty());
    assert_eq!(script.lock().unwrap().incoming.front().unwrap(), b"LATER");
    let mut bytes = [0; 20];
    assert_eq!(source.read(&mut bytes).unwrap(), 3);
    assert_eq!(&bytes[..3], b"OLD");
    assert_eq!(source.read(&mut bytes).unwrap(), 5);
    assert_eq!(&bytes[..5], b"LATER");
}

// Checks known difference KD-NS1 of `rtklib2_stream::ntrip`: the status text hides
// the password and has no control character. Rule of rtklib2. The last block checks
// KD-N3 of `rtklib2_formats::ntrip`: an `ERROR` answer with no line end waits for
// more bytes, so a later `OK` line accepts the connection; RTKLIB-EX refuses at
// once.
#[test]
fn ntrips_parser_boundaries_and_credentials_hidden() {
    let secret = ["hid", "den"].concat();
    for answer in [
        b"ERROR - Bad Mountpoint\r\n".to_vec(),
        format!("ERROR {secret}\x1b\n\r\n").into_bytes(),
        format!("ERROR {secret}\0OK\r\n").into_bytes(),
        [b"ERROR ".as_slice(), &[b'x'; 26]].concat(),
        vec![b'x'; MAX_ANSWER],
    ] {
        let (mut source, script) = core();
        source.password = Some(secret.clone());
        script.lock().unwrap().incoming.push_back(answer);
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert!(matches!(
            source.state(),
            StreamState::Error | StreamState::Waiting
        ));
        let message = source.message().unwrap();
        assert!(!message.contains(&secret), "credential leak");
        assert!(!message.chars().any(char::is_control), "control leak");
        assert!(source.buffer.is_empty());
    }
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"ERROR partial".to_vec());
    assert_eq!(source.write(b"A").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b" OK\r\ntail".to_vec());
    assert_eq!(source.write(b"B").unwrap(), 1);
    assert_eq!(source.buffer, b"tail");
}

// The blocks with a CR, an LF or a 0 byte in the password, the mountpoint or the
// STR text check known difference KD-N5 of `rtklib2_formats::ntrip`: these give
// `Error::NtripRequest`; RTKLIB-EX puts the text into the request as it is. Rule of
// rtklib2. The proxy block checks KD-NC4 of `crate::ntrip`: a mountpoint in the
// proxy text is an error; RTKLIB-EX ignores it.
#[test]
fn ntrips_constructor_fields_defaults_and_diagnostics() {
    use crate::path::{Direction, StreamPath, parse_stream};
    let secret = ["hid", "den"].concat();
    for (port, expected) in [("", 80), (":1234", 1234)] {
        let (StreamPath::NtripServer(path), _) = parse_stream(
            &format!("ntrips://user:pw@127.0.0.1{port}/MOUNT:RTCM3"),
            Direction::Output,
        )
        .unwrap() else {
            panic!("path kind")
        };
        let source = NtripServerStream::new(&path, &StreamOptions::default()).unwrap();
        assert!(format!("{:?}", source.core.tcp).contains(&format!("port: {expected},")));
    }
    let (StreamPath::NtripServer(mut path), _) =
        parse_stream("ntrips://127.0.0.1/MOUNT", Direction::Output).unwrap()
    else {
        panic!("path kind")
    };
    for field in ["password", "mountpoint", "STR"] {
        for bad in ['\r', '\n', '\0'] {
            let mut path = path.clone();
            let target = match field {
                "password" => &mut path.password,
                "mountpoint" => &mut path.mountpoint,
                _ => &mut path.extra,
            };
            *target = format!("{secret}{bad}");
            let error = NtripServerStream::new(&path, &StreamOptions::default()).unwrap_err();
            assert!(matches!(error, Error::NtripRequest(_)));
            assert!(
                !format!("{error:?} {error}").contains(&secret),
                "field leak"
            );
        }
    }
    path.password = secret.clone();
    path.host = secret.clone();
    path.mountpoint = secret.clone();
    path.extra = secret.clone();
    let source = NtripServerStream::new(&path, &StreamOptions::default()).unwrap();
    for text in [format!("{source:?}"), format!("{source:#?}")] {
        assert!(!text.contains(&secret), "debug leak");
        assert!(!text.contains("SOURCE"), "request leak");
    }
    for proxy in [
        format!("127.0.0.1:123/{secret}"),
        format!("127.0.0.1:{secret}"),
    ] {
        let options = StreamOptions {
            proxy: Some(proxy),
            ..StreamOptions::default()
        };
        let error = NtripServerStream::new(&path, &options).unwrap_err();
        assert!(matches!(
            error,
            Error::InvalidPathPart { .. } | Error::InvalidPort(_)
        ));
        assert!(
            !format!("{error:?} {error}").contains(&secret),
            "proxy leak"
        );
    }
    let options = StreamOptions {
        timeout: Some(Duration::MAX),
        ..StreamOptions::default()
    };
    assert!(matches!(
        NtripServerStream::new(&path, &options),
        Err(Error::Io(_))
    ));
}

#[test]
fn ntrips_answer_size_and_nul_boundaries() {
    // The read cap of RTKLIB-EX is 32767; formats module owns earlier refusal.
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(vec![b'x'; MAX_ANSWER - 1]);
    assert_eq!(source.write(b"A").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    assert_eq!(source.buffer.len(), MAX_ANSWER - 1);
    script.lock().unwrap().incoming.push_back(vec![b'x']);
    assert_eq!(source.write(b"B").unwrap(), 0);
    assert_eq!(source.message().as_deref(), Some("response overflow"));
    assert!(source.buffer.is_empty());
    assert!(!script.lock().unwrap().socket);
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back([b"ERROR ".as_slice(), &[b'x'; 25]].concat());
    assert_eq!(source.write(b"A").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    script.lock().unwrap().incoming.push_back(vec![b'x']);
    assert_eq!(source.write(b"B").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Error);
    assert_eq!(source.message().as_deref(), Some("ERROR - source refused"));
    let (mut source, script) = core();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"prefix\0OK\r\n".to_vec());
    assert_eq!(source.write(b"A").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    assert_eq!(source.write(b"B").unwrap(), 0);
    assert_eq!(source.state(), StreamState::Waiting);
}
