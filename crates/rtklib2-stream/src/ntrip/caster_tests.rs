use rtklib2_core::time::CalendarFields;

use super::*;
use crate::path::StreamPath;
use crate::tcp::{MAX_CLIENTS, NoWait, WRITE_CHUNK};
use std::collections::VecDeque;
use std::io::{ErrorKind, Write};
use std::sync::{Arc, Mutex};

// Some tests check a rule of rtklib2 from the module documentation of
// `crate::ntrip`: KD-CAS1 (wait for an incomplete request), KD-CAS2 (one write
// budget per client), KD-CAS3 (count of a write) and KD-CAS4 (status and idle
// progress).

const REQUEST: &[u8] = include_bytes!("../../../../testdata/reference/str2str_ntrip_request_a.txt");
const ICY: &[u8] = b"ICY 200 OK\r\n";
const UNAUTHORIZED: &[u8] = b"HTTP/1.0 401 Unauthorized\r\n";
/// Pending request policy: 5 s from accept, even while bytes arrive.
const PENDING_REQUEST_AGE: Duration = Duration::from_secs(5);
/// RTKLIB-EX rejects requests at 32767 bytes (RTKLIB-EX value; source, read).
const C_REQUEST_REFUSAL_BYTES: usize = 32_767;
/// Finite loopback peer guard, independent of the pending request policy.
const PEER_GUARD: Duration = Duration::from_secs(10);
type Slots = Vec<Option<Client<FakeSocket, CasterPhase>>>;

pub(crate) struct Script {
    now: Instant,
    pub(crate) incoming: VecDeque<std::io::Result<Vec<u8>>>,
    pub(crate) sends: VecDeque<(Duration, std::io::Result<usize>)>,
    pub(crate) written: Vec<u8>,
    writes: Vec<usize>,
    pub(crate) reads: usize,
    modes: Vec<bool>,
    timeouts: Vec<Duration>,
    restore_fails: bool,
    drops: usize,
}

pub(crate) struct FakeSocket(Arc<Mutex<Script>>);

impl Read for FakeSocket {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let mut s = self.0.lock().unwrap();
        s.reads += 1;
        if buffer.is_empty() {
            return Ok(0);
        }
        let bytes = s
            .incoming
            .pop_front()
            .unwrap_or_else(|| Err(ErrorKind::WouldBlock.into()))?;
        let count = bytes.len().min(buffer.len());
        buffer[..count].copy_from_slice(&bytes[..count]);
        if count < bytes.len() {
            s.incoming.push_front(Ok(bytes[count..].to_vec()));
        }
        Ok(count)
    }
}
impl Write for FakeSocket {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut s = self.0.lock().unwrap();
        assert!(s.writes.len() < 100, "bounded native writes");
        s.writes.push(bytes.len());
        let (after, result) = s
            .sends
            .pop_front()
            .unwrap_or((Duration::ZERO, Ok(bytes.len())));
        s.now += after;
        let count = result?.min(bytes.len());
        s.written.extend_from_slice(&bytes[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl TimedWrite for FakeSocket {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.0.lock().unwrap().timeouts.push(timeout);
        Ok(())
    }
    fn now(&self) -> Instant {
        self.0.lock().unwrap().now
    }
}
impl NoWait for FakeSocket {
    fn set_no_wait(&mut self, mode: bool) -> std::io::Result<()> {
        let mut s = self.0.lock().unwrap();
        s.modes.push(mode);
        if mode && s.restore_fails {
            Err(ErrorKind::PermissionDenied.into())
        } else {
            Ok(())
        }
    }
}
impl ServerSocket for FakeSocket {
    fn peek(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let s = self.0.lock().unwrap();
        match s.incoming.front() {
            Some(Ok(bytes)) => {
                let count = bytes.len().min(buffer.len());
                buffer[..count].copy_from_slice(&bytes[..count]);
                Ok(count)
            }
            Some(Err(error)) => Err(error.kind().into()),
            None => Err(ErrorKind::WouldBlock.into()),
        }
    }
}
impl Drop for FakeSocket {
    fn drop(&mut self) {
        self.0.lock().unwrap().drops += 1;
    }
}

fn socket(
    bytes: Option<Vec<u8>>,
    ready: bool,
) -> (Option<Client<FakeSocket, CasterPhase>>, Arc<Mutex<Script>>) {
    let now = Instant::now();
    let script = Arc::new(Mutex::new(Script {
        now,
        incoming: bytes.into_iter().map(Ok).collect(),
        sends: VecDeque::new(),
        written: Vec::new(),
        writes: Vec::new(),
        reads: 0,
        modes: Vec::new(),
        timeouts: Vec::new(),
        restore_fails: false,
        drops: 0,
    }));
    let client = Client {
        socket: FakeSocket(Arc::clone(&script)),
        address: "127.0.0.1".into(),
        phase: if ready {
            CasterPhase::Ready
        } else {
            CasterPhase::pending(now)
        },
    };
    (Some(client), script)
}
fn settings() -> (NtripPath, StreamOptions) {
    let (StreamPath::NtripCaster(path), _) = crate::path::parse_stream(
        "ntripc://user:pw@127.0.0.1/MOUNT:RTCM3",
        crate::path::Direction::Output,
    )
    .unwrap() else {
        panic!("caster path")
    };
    let options = StreamOptions {
        timeout: Some(Duration::from_millis(100)),
        clock: Clock::manual(
            rtklib2_core::time::Time::from_calendar(CalendarFields::from_raw([
                2026., 1., 2., 3., 4., 5.,
            ]))
            .unwrap(),
            0,
        ),
        ..StreamOptions::default()
    };
    (path, options)
}
fn state() -> CasterState {
    let (path, options) = settings();
    CasterState::new(&path, &options).unwrap()
}
fn scripts(script: &Arc<Mutex<Script>>, entries: &[(u64, Result<usize, ErrorKind>)]) {
    script
        .lock()
        .unwrap()
        .sends
        .extend(entries.iter().map(|(ms, result)| {
            (
                Duration::from_millis(*ms),
                result.map_err(std::io::Error::from),
            )
        }));
}

pub(crate) struct Harness {
    state: CasterState,
    slots: Slots,
}

impl Harness {
    pub(crate) fn add_client(&mut self) -> Arc<Mutex<Script>> {
        assert!(self.slots.len() < MAX_CLIENTS);
        let (client, script) = socket(Some(REQUEST.to_vec()), false);
        self.slots.push(client);
        script
    }
    pub(crate) fn clear(&mut self) {
        self.slots.clear();
    }
}
struct HarnessStream(Arc<Mutex<Harness>>);
impl ByteStream for HarnessStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut h = self.0.lock().unwrap();
        let Harness { state, slots } = &mut *h;
        state.poll(slots);
        Ok(state.read(slots, buffer))
    }
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let mut h = self.0.lock().unwrap();
        let Harness { state, slots } = &mut *h;
        state.poll(slots);
        Ok(state.write(slots, bytes))
    }
    fn state(&self) -> StreamState {
        let h = self.0.lock().unwrap();
        h.state.state(&h.slots)
    }
}
pub(crate) fn scripted_caster() -> (Box<dyn ByteStream>, Arc<Mutex<Harness>>) {
    let harness = Arc::new(Mutex::new(Harness {
        state: state(),
        slots: Vec::new(),
    }));
    (Box::new(HarnessStream(Arc::clone(&harness))), harness)
}

// The first block checks known difference KD-CAS1 of `rtklib2_stream::ntrip`: an
// incomplete request waits and nothing is written; RTKLIB-EX closes it at once.
// Rule of rtklib2.
#[test]
fn ntripc_protocol_owner_boundaries() {
    let mut state = state();
    let (client, script) = socket(Some(b"GET /MOUNT HTTP/1.0\r\n".to_vec()), false);
    let mut slots = vec![client];
    state.poll(&mut slots);
    assert_eq!(state.state(&slots), StreamState::Waiting);
    script.lock().unwrap().incoming.push_back(Ok(
        b"Authorization: Basic dXNlcjpwdw==\r\nUser-Agent: test\r".to_vec(),
    ));
    state.poll(&mut slots);
    assert!(script.lock().unwrap().written.is_empty());
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(Ok(b"\n".to_vec()));
    state.poll(&mut slots);
    assert!(slots[0].as_ref().unwrap().phase.ready());
    assert_eq!(script.lock().unwrap().written, ICY);
    for (request, ready, answer) in [
        (REQUEST.to_vec(), true, ICY),
        (
            String::from_utf8(REQUEST.to_vec())
                .unwrap()
                .replace("HTTP/1.0", "HTTP/1.1")
                .into_bytes(),
            true,
            ICY,
        ),
        (
            b"GET /MOUNT HTTP/2.0\r\nUser-Agent: x\r\n".to_vec(),
            false,
            &[][..],
        ),
        (
            b"GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n".to_vec(),
            false,
            UNAUTHORIZED,
        ),
        (
            b"GET /MOUNT HTTP/1.0\r\nuser-agent: x\r\n".to_vec(),
            false,
            &[],
        ),
        (
            b"\0GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n".to_vec(),
            false,
            &[],
        ),
        (
            b"SOURCE pw MOUNT\r\nSource-Agent: NTRIP test\r\nSTR: RTCM3\r\n\r\n".to_vec(),
            false,
            &[],
        ),
    ] {
        let (client, script) = socket(Some(request), false);
        let mut slots = vec![client];
        state.poll(&mut slots);
        assert_eq!(slots[0].as_ref().is_some_and(|c| c.phase.ready()), ready);
        assert_eq!(script.lock().unwrap().written, answer);
        if !ready && slots[0].is_some() {
            script.lock().unwrap().now += PENDING_REQUEST_AGE;
            state.poll(&mut slots);
            assert!(slots[0].is_none());
        }
    }
    for (size, accepted, answer) in [
        (C_REQUEST_REFUSAL_BYTES - 1, true, ICY),
        (C_REQUEST_REFUSAL_BYTES, false, &[][..]),
    ] {
        let mut bytes = REQUEST.to_vec();
        bytes.resize(size, b' ');
        let (client, script) = socket(Some(bytes), false);
        let mut slots = vec![client];
        state.poll(&mut slots);
        assert_eq!(slots[0].is_some(), accepted);
        state.poll(&mut slots);
        let s = script.lock().unwrap();
        assert_eq!(s.reads, 1);
        assert_eq!(s.written, answer);
        assert!(s.incoming.is_empty());
    }
    // Missing auth at complete agent line rejects; later auth cannot repair it.
    let (client, script) = socket(
        Some(b"GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n".to_vec()),
        false,
    );
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(Ok(REQUEST.to_vec()));
    let mut slots = vec![client];
    state.poll(&mut slots);
    assert!(slots[0].is_none());
    assert_eq!(script.lock().unwrap().reads, 1);
}

#[test]
fn ntripc_literal_table_date_and_authentication() {
    // Bytes read from the RTKLIB-EX source. Independent literal, no C-run claim.
    let expected = b"SOURCETABLE 200 OK\r\nServer: RTKLIB EX 2.5.1\r\nDate: 2026/01/02 03:04:05 UTC\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: 33\r\n\r\nSTR;MOUNT;RTCM3\r\nENDSOURCETABLE\r\n";
    let mut state = state();
    for request in [
        include_bytes!("../../../../testdata/reference/str2str_ntrip_request_c.txt").as_slice(),
        b"GET /OTHER HTTP/1.0\r\nUser-Agent: x\r\n",
    ] {
        let (client, script) = socket(Some(request.to_vec()), false);
        let mut slots = vec![client];
        state.poll(&mut slots);
        assert!(slots[0].is_none());
        assert_eq!(script.lock().unwrap().written, expected);
    }
    state.clock.advance(1000);
    state.table = "é".into();
    let (client, script) = socket(Some(b"GET / HTTP/1.0\r\nUser-Agent: x\r\n".to_vec()), false);
    state.poll(&mut [client]);
    let s = script.lock().unwrap();
    let text = std::str::from_utf8(&s.written).unwrap();
    assert!(text.contains("Date: 2026/01/02 03:04:06 UTC\r\n"));
    assert!(text.contains("Content-Length: 30\r\n"));
    assert!(text.ends_with("STR;MOUNT;é\r\nENDSOURCETABLE\r\n"));
    drop(s);
    state.password.clear();
    let (client, script) = socket(
        Some(b"xGET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n".to_vec()),
        false,
    );
    let mut slots = vec![client];
    state.poll(&mut slots);
    assert!(slots[0].as_ref().unwrap().phase.ready());
    assert_eq!(script.lock().unwrap().written, ICY);
    let (StreamPath::NtripCaster(path), _) = crate::path::parse_stream(
        "ntripc://:pw@127.0.0.1/MOUNT:RTCM3",
        crate::path::Direction::Output,
    )
    .unwrap() else {
        panic!("caster path")
    };
    let (_, options) = settings();
    state = CasterState::new(&path, &options).unwrap();
    assert!(state.user.is_empty());
    let token = rtklib2_formats::ntrip::base64_encode(b":pw");
    let request =
        format!("GET /MOUNT HTTP/1.0\r\nAuthorization: Basic {token}\r\nUser-Agent: x\r\n");
    let (client, _) = socket(Some(request.into_bytes()), false);
    let mut slots = vec![client];
    state.poll(&mut slots);
    assert!(slots[0].as_ref().unwrap().phase.ready());
}

// Checks known differences KD-CAS1 and KD-CAS2 of `rtklib2_stream::ntrip`: an
// incomplete request waits up to 5 s from accept, where RTKLIB-EX closes it at
// once; a reply that the client takes only in part closes the client (case 3),
// where RTKLIB-EX keeps a client after a short reply. Rules of rtklib2. The state
// `Waiting` right after a close is known difference KD-CAS4 of
// `rtklib2_stream::ntrip`: RTKLIB-EX copies the state of the TCP server at the
// start of each call, before it handles the clients, so it shows the state 2 right
// after the close and after its next call.
#[test]
fn ntripc_request_timeout_and_slots() {
    for reason in 0..5 {
        let mut state = state();
        let (client, script) = socket(Some(b"GET /MOUNT HTTP/1.0\r\n".to_vec()), false);
        let mut slots: Slots = (0..MAX_CLIENTS).map(|_| None).collect();
        slots[7] = client;
        state.poll(&mut slots);
        script.lock().unwrap().now += PENDING_REQUEST_AGE - Duration::from_nanos(1);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(Ok(b"Authorization:".to_vec()));
        state.poll(&mut slots);
        assert!(slots[7].is_some());
        match reason {
            0 => script.lock().unwrap().incoming.push_back(Ok(Vec::new())),
            1 => script
                .lock()
                .unwrap()
                .incoming
                .push_back(Err(ErrorKind::ConnectionReset.into())),
            2 => {
                let mut s = script.lock().unwrap();
                s.now += Duration::from_nanos(1);
                s.incoming.push_back(Ok(b"x".to_vec()));
            }
            3 => {
                slots[7].as_mut().unwrap().phase = CasterPhase::pending(script.lock().unwrap().now);
                script
                    .lock()
                    .unwrap()
                    .incoming
                    .push_back(Ok(REQUEST.to_vec()));
                scripts(&script, &[(0, Ok(3)), (0, Err(ErrorKind::WouldBlock))]);
            }
            _ => {
                slots[7].as_mut().unwrap().phase = CasterPhase::Ready;
                scripts(&script, &[(0, Err(ErrorKind::BrokenPipe))]);
            }
        }
        if reason == 4 {
            assert_eq!(state.write(&mut slots, b"DATA"), 0);
        } else {
            state.poll(&mut slots);
        }
        assert!(slots[7].is_none(), "closed slot");
        if reason == 2 {
            let s = script.lock().unwrap();
            assert_eq!(s.reads, 2);
            assert_eq!(s.incoming.front().unwrap().as_ref().unwrap(), b"x");
        }
        assert_eq!(script.lock().unwrap().drops, 1);
        assert_eq!(state.state(&slots), StreamState::Waiting);
        let (replacement, next) = socket(Some(b"GET /MOUNT HTTP/1.0\r\n".to_vec()), false);
        slots[7] = replacement;
        state.poll(&mut slots);
        assert_eq!(state.write(&mut slots, b"OLD"), 0);
        assert!(next.lock().unwrap().written.is_empty());
        next.lock().unwrap().incoming.push_back(Ok(
            b"Authorization: Basic dXNlcjpwdw==\r\nUser-Agent: x\r\n".to_vec(),
        ));
        state.poll(&mut slots);
        assert_eq!(state.write(&mut slots, b"NEW"), 3);
        assert_eq!(next.lock().unwrap().written, b"ICY 200 OK\r\nNEW");
    }
}

// Checks known difference KD-CAS2 of `rtklib2_stream::ntrip`: one bounded write
// budget per client, with one original deadline. RTKLIB-EX sends a reply once. Rule
// of rtklib2.
#[test]
fn ntripc_bounded_reply_and_data() {
    let mut state = state();
    for result in [
        Err(ErrorKind::Interrupted),
        Err(ErrorKind::WouldBlock),
        Err(ErrorKind::BrokenPipe),
        Ok(0),
    ] {
        let (client, script) = socket(Some(REQUEST.to_vec()), false);
        scripts(&script, &[(0, Ok(3)), (0, result)]);
        let mut slots = vec![client];
        state.poll(&mut slots);
        let interrupted = result == Err(ErrorKind::Interrupted);
        assert_eq!(slots[0].is_some(), interrupted);
        assert_eq!(
            state.write(&mut slots, b"DATA"),
            if interrupted { 4 } else { 0 }
        );
        let s = script.lock().unwrap();
        assert_eq!(
            s.modes,
            if interrupted {
                vec![false, true, false, true]
            } else {
                vec![false, true]
            }
        );
        assert_eq!(
            s.written,
            if interrupted {
                b"ICY 200 OK\r\nDATA".as_slice()
            } else {
                &ICY[..3]
            }
        );
    }
    // One original deadline, chunk cap, no renewed budget after short/interrupt.
    let (client, script) = socket(None, true);
    scripts(
        &script,
        &[
            (30, Ok(WRITE_CHUNK)),
            (40, Err(ErrorKind::Interrupted)),
            (30, Ok(5)),
        ],
    );
    let mut slots = vec![client];
    assert_eq!(
        state.write(&mut slots, &vec![7; 3 * WRITE_CHUNK]),
        WRITE_CHUNK + 5
    );
    assert!(slots[0].is_none());
    let s = script.lock().unwrap();
    assert_eq!(s.writes, [WRITE_CHUNK; 3]);
    assert_eq!(s.timeouts, [100, 70, 30].map(Duration::from_millis));
    assert_eq!(s.modes, [false, true]);
    drop(s);
    for kind in [
        ErrorKind::WouldBlock,
        ErrorKind::TimedOut,
        ErrorKind::BrokenPipe,
    ] {
        let (client, script) = socket(None, true);
        scripts(&script, &[(100, Err(kind))]);
        let mut slots = vec![client];
        assert_eq!(state.write(&mut slots, b"DATA"), 0);
        assert!(slots[0].is_none());
        assert_eq!(script.lock().unwrap().modes, [false, true]);
    }
    for timeout in [None, Some(Duration::ZERO)] {
        let (path, mut options) = settings();
        options.timeout = timeout;
        let mut state = CasterState::new(&path, &options).unwrap();
        let (client, script) = socket(Some(REQUEST.to_vec()), false);
        state.poll(&mut [client]);
        assert_eq!(script.lock().unwrap().timeouts, [Duration::from_secs(10)]);
    }
}

// The last assert, the state `Waiting` right after the last client failed, is known
// difference KD-CAS4 of `rtklib2_stream::ntrip`: RTKLIB-EX copies the state of the
// TCP server at the start of each call, before it handles the clients, so it shows
// the state 2 right after the close and after its next call. Rule of rtklib2.
#[test]
fn ntripc_read_contract_and_return_tail() {
    let mut state = state();
    let mut request = REQUEST.to_vec();
    request.extend_from_slice(b"SYNTHETIC\r\n");
    let (first, script) = socket(Some(request), false);
    let (second, other) = socket(None, true);
    let mut slots = vec![first, second];
    state.poll(&mut slots);
    let mut buffer = [0; 64];
    assert_eq!(state.read(&mut slots, &mut buffer), 0);
    assert_eq!(state.state(&slots), StreamState::Connected);
    assert_eq!(state.read(&mut slots, &mut []), 0);
    assert!(slots.iter().all(Option::is_some));
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(Ok(b"SYNTHETIC\r\n".to_vec()));
    assert_eq!(state.read(&mut slots, &mut buffer), 11);
    assert_eq!(&buffer[..11], b"SYNTHETIC\r\n");
    assert_eq!(state.read(&mut slots, &mut buffer), 0);
    other
        .lock()
        .unwrap()
        .incoming
        .push_back(Ok(b"SECOND".to_vec()));
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(Ok(b"FIRST".to_vec()));
    assert_eq!(state.read(&mut slots, &mut buffer), 5);
    assert_eq!(&buffer[..5], b"FIRST");
    assert_eq!(state.read(&mut slots, &mut buffer), 6);
    assert_eq!(&buffer[..6], b"SECOND");
    script.lock().unwrap().incoming.push_back(Ok(Vec::new()));
    state.read(&mut slots, &mut buffer);
    assert!(slots[0].is_none() && slots[1].is_some());
    other
        .lock()
        .unwrap()
        .incoming
        .push_back(Err(ErrorKind::ConnectionReset.into()));
    state.read(&mut slots, &mut buffer);
    assert_eq!(state.state(&slots), StreamState::Waiting);
}
// Checks known difference KD-CAS2 of `rtklib2_stream::ntrip`: one bounded write
// budget per client for a refusal or a table. RTKLIB-EX sends a reply once. Rule of
// rtklib2.
#[test]
fn ntripc_complete_refusal_table_budget_and_restored_mode() {
    let mut state = state();
    for (request, expected) in [
        (
            b"GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n".as_slice(),
            UNAUTHORIZED,
        ),
        (
            b"GET /OTHER HTTP/1.0\r\nUser-Agent: x\r\n".as_slice(),
            b"SOURCETABLE 200 OK\r\n".as_slice(),
        ),
    ] {
        let (client, script) = socket(Some(request.to_vec()), false);
        scripts(
            &script,
            &[(10, Ok(3)), (20, Err(ErrorKind::Interrupted)), (10, Ok(2))],
        );
        let mut slots = vec![client];
        state.poll(&mut slots);
        assert!(slots[0].is_none());
        let s = script.lock().unwrap();
        assert!(s.written.starts_with(expected));
        assert_eq!(s.modes, [false, true]);
        assert_eq!(s.timeouts, [100, 90, 70, 60].map(Duration::from_millis));
    }
    state.table = "T".repeat(3 * WRITE_CHUNK);
    let (client, script) = socket(Some(b"GET / HTTP/1.0\r\nUser-Agent: x\r\n".to_vec()), false);
    scripts(&script, &[(60, Ok(WRITE_CHUNK)), (40, Ok(3))]);
    state.poll(&mut [client]);
    let s = script.lock().unwrap();
    assert_eq!(s.written.len(), WRITE_CHUNK + 3);
    assert_eq!(s.writes, [WRITE_CHUNK; 2]);
    assert_eq!(s.timeouts, [100, 40].map(Duration::from_millis));
    assert_eq!(s.modes, [false, true]);
    drop(s);
    let (client, script) = socket(None, true);
    script.lock().unwrap().restore_fails = true;
    let mut slots = vec![client];
    assert_eq!(state.write(&mut slots, b"DATA"), 4);
    assert!(slots[0].is_none());
    assert_eq!(script.lock().unwrap().modes, [false, true]);
    let (client, script) = socket(None, true);
    let mut slots = vec![client];
    assert_eq!(state.write(&mut slots, &[]), 0);
    assert!(script.lock().unwrap().writes.is_empty());
    assert!(script.lock().unwrap().modes.is_empty());
}

// The last block checks known difference KD-CAS1 of `rtklib2_stream::ntrip`: a
// request just under the refusal size with no end waits and keeps its slot;
// RTKLIB-EX closes missing parts at once. Rule of rtklib2.
#[test]
fn ntripc_protocol_first_authorization_nul_and_absolute_url() {
    let mut state = state();
    let token = rtklib2_formats::ntrip::base64_encode(b"user:wrong");
    for auth in [
        format!("Authorization: Basic {token}\r\nAuthorization: Basic dXNlcjpwdw==\r\n"),
        format!("authorization: Basic dXNlcjpwdw==\r\nAuthorization: Basic {token}\r\n"),
    ] {
        let request = format!("GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n{auth}");
        let (client, script) = socket(Some(request.into_bytes()), false);
        let mut slots = vec![client];
        state.poll(&mut slots);
        assert!(slots[0].is_none());
        assert_eq!(script.lock().unwrap().written, UNAUTHORIZED);
    }
    for request in [
        include_bytes!("../../../../testdata/reference/str2str_ntrip_request_b.txt").as_slice(),
        include_bytes!("../../../../testdata/reference/str2str_ntrip_request_d.txt").as_slice(),
    ] {
        let (client, script) = socket(Some(request.to_vec()), false);
        let mut slots = vec![client];
        state.poll(&mut slots);
        assert!(slots[0].is_none());
        assert!(
            script
                .lock()
                .unwrap()
                .written
                .starts_with(b"SOURCETABLE 200 OK\r\n")
        );
    }
    let mut request = REQUEST.to_vec();
    request.extend_from_slice(b"\0untrusted GET tail");
    let (client, script) = socket(Some(request), false);
    let mut slots = vec![client];
    state.poll(&mut slots);
    assert!(slots[0].as_ref().unwrap().phase.ready());
    assert_eq!(script.lock().unwrap().written, ICY);
    let (client, script) = socket(Some(vec![b'x'; C_REQUEST_REFUSAL_BYTES - 1]), false);
    let mut slots = vec![client];
    state.poll(&mut slots);
    assert!(slots[0].is_some());
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(Ok(b"xx".to_vec()));
    state.poll(&mut slots);
    state.poll(&mut slots);
    assert!(slots[0].is_none());
    let s = script.lock().unwrap();
    assert_eq!(s.reads, 2);
    assert_eq!(s.incoming.len(), 1);
    assert_eq!(s.incoming.front().unwrap().as_ref().unwrap(), b"x");
    assert!(s.written.is_empty());
}

// Known difference KD-TC7 of `rtklib2_stream::tcp`: after a failed accept the
// state is `Error` and `read` and `write` give `Err`; RTKLIB-EX shows the state 0
// from its next call, with no client, and reads and writes nothing more.
#[test]
fn ntripc_credentials_hidden_and_accept_failure_is_permanent() {
    let (mut path, options) = settings();
    let secret = ["hid", "den"].concat();
    path.password = secret.clone();
    path.user = secret.clone();
    path.mountpoint = secret.clone();
    path.extra = secret.clone();
    let token = rtklib2_formats::ntrip::base64_encode(format!("{secret}:{secret}").as_bytes());
    let mut caster =
        NtripCasterStream::bind("127.0.0.1:0".parse().unwrap(), &path, &options).unwrap();
    let error = std::io::Error::new(
        ErrorKind::ConnectionAborted,
        format!("{secret} {token}\r\n"),
    );
    let first = caster.accept_failed(&error);
    let mut values = vec![
        format!("{caster:?}"),
        format!("{caster:#?}"),
        first.to_string(),
        format!("{first:?}"),
        caster.message().unwrap(),
    ];
    assert_eq!(caster.state(), StreamState::Error);
    for _ in 0..2 {
        for result in [caster.read(&mut [0; 8]), caster.write(b"DATA")] {
            let error = result.unwrap_err();
            assert!(
                matches!(&error, Error::Io(error) if error.kind() == ErrorKind::ConnectionAborted)
            );
            values.push(error.to_string());
        }
    }
    for value in values {
        assert!(!value.contains(&secret), "password leak");
        assert!(!value.contains(&token), "encoded credential leak");
        assert!(
            !value.contains('\r') && !value.contains('\n'),
            "control leak"
        );
    }
    // Dynamic address text is redacted too, even when it matches password.
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = held.local_addr().unwrap();
    path.password = address.port().to_string();
    let error = NtripCasterStream::bind(address, &path, &options).unwrap_err();
    assert!(matches!(&error, Error::Open { path, .. } if path.contains("[redacted]")));
    assert!(
        !format!("{error:?} {error}").contains(&path.password),
        "bind diagnostic leak"
    );
}
// Known difference KD-CAS4 of `rtklib2_stream::ntrip`: a write sees the close or
// the error of a client first and closes that slot without writing to it; RTKLIB-EX
// reads from the clients only in a read. Rule of rtklib2.
#[test]
fn ntripc_write_observes_eof_or_error_and_preserves_healthy_peer() {
    for kind in [None, Some(ErrorKind::ConnectionReset)] {
        let mut state = state();
        let (closed, failed) = socket(None, true);
        failed.lock().unwrap().incoming.push_back(match kind {
            None => Ok(Vec::new()),
            Some(kind) => Err(kind.into()),
        });
        let (healthy, received) = socket(None, true);
        let mut slots = vec![closed, healthy];
        assert_eq!(state.write(&mut slots, b"DATA"), 4);
        assert!(slots[0].is_none() && slots[1].is_some());
        assert!(failed.lock().unwrap().written.is_empty());
        assert_eq!(failed.lock().unwrap().drops, 1);
        assert_eq!(received.lock().unwrap().written, b"DATA");
    }
}

#[test]
fn ntripc_drop_closes_pending_owned_peer() {
    let (path, options) = settings();
    let mut caster =
        NtripCasterStream::bind("127.0.0.1:0".parse().unwrap(), &path, &options).unwrap();
    let mut peer = TcpStream::connect_timeout(&caster.local_addr().unwrap(), PEER_GUARD).unwrap();
    peer.set_read_timeout(Some(PEER_GUARD)).unwrap();
    peer.set_write_timeout(Some(PEER_GUARD)).unwrap();
    let partial = b"GET /MOUNT HTTP/1.0\r\n";
    peer.write_all(partial).unwrap();
    let start = Instant::now();
    loop {
        caster.poll().unwrap();
        if caster.sockets.slots.iter().flatten().any(|client| {
            matches!(&client.phase, CasterPhase::Pending { request, .. } if request == partial)
        }) {
            break;
        }
        assert!(start.elapsed() < PEER_GUARD, "pending peer guard");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(caster.state(), StreamState::Waiting);
    drop(caster);
    assert_eq!(peer.read(&mut [0; 1]).unwrap(), 0);
}
