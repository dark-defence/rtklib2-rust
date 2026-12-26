//! The corrections of a caster with the receivers of the program: who gets them, and
//! what happens when a port or a caster comes and goes. No port and no network.

use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::{Duration, Instant};

use super::App;
use crate::corrections::State;
use crate::corrections::tests::{Fed, WAIT, fed};
use crate::ntrip_session::CasterHandle;
use crate::ntrip_session::tests::messages_of;
use crate::receivers::ReceiverId;
use crate::session::{Command, Event, SessionHandle};

/// How long a test waits for the port before it feeds the caster again.
const RETRY: Duration = Duration::from_millis(50);

/// The ends of a made-up port, as the test holds them.
pub(crate) type Port = (Receiver<Command>, SyncSender<Event>);

/// Gives the entry `id` a port with no thread. Drop the ends before the program.
pub(crate) fn plug(app: &mut App, id: ReceiverId) -> Port {
    let (session, commands, events) = SessionHandle::fed();
    let selected = app.receivers.selected().id();
    app.receivers.select(id);
    app.entry_mut().set_session(session);
    app.receivers.select(selected);
    (commands, events)
}

fn poll(app: &mut App) {
    let ctx = app.ctx.clone();
    app.poll(&ctx);
}

/// Feeds the caster a message again and again until the port gets corrections, because
/// its thread may read one before it has the port; returns their bytes.
fn corrections_at(app: &mut App, port: &Port, feed: &Sender<Vec<u8>>) -> Vec<u8> {
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < WAIT, "no corrections");
        feed.send(message()).expect("fed");
        poll(app);
        while let Ok(command) = port.0.recv_timeout(RETRY) {
            if let Command::Corrections(corrections) = command
                && !corrections.bytes.is_empty()
            {
                return corrections.bytes;
            }
        }
    }
}

fn message() -> Vec<u8> {
    messages_of("rtcm/station_in_b.rtcm3").swap_remove(0)
}

/// Two entries, A and B; B is selected.
fn two() -> (App, ReceiverId, ReceiverId) {
    let mut app = App::offline();
    let a = app.entry().id();
    let b = app.receivers.add_selected();
    (app, a, b)
}

/// Gives the entry `id` the connection `handle`.
fn open(app: &mut App, id: ReceiverId, handle: CasterHandle) {
    let selected = app.receivers.selected().id();
    app.receivers.select(id);
    app.entry_mut().corrections.open(handle);
    app.receivers.select(selected);
}

#[test]
fn the_corrections_of_one_receiver_never_reach_the_port_of_another() {
    let (mut app, a, b) = two();
    let (port_a, port_b) = (plug(&mut app, a), plug(&mut app, b));
    let (handle, feed, _) = fed();
    open(&mut app, a, handle);
    for selected in [a, b] {
        app.receivers.select(selected);
        assert_eq!(corrections_at(&mut app, &port_a, &feed), message());
    }
    let others: Vec<Command> = port_b.0.try_iter().collect();
    assert!(others.is_empty(), "{others:?}");
    let other = app.receivers.get(b).expect("B");
    assert_eq!(other.corrections.state, State::Idle);
    assert_eq!(other.corrections.received.bytes, 0);
}

#[test]
fn a_port_comes_and_goes_and_the_caster_stays() {
    let mut app = App::offline();
    let id = app.entry().id();
    let (handle, feed, _) = fed();
    open(&mut app, id, handle);
    feed.send(message()).expect("fed");
    let size = message().len() as u64;
    while app.entry().corrections.received.bytes != size {
        std::thread::yield_now();
        poll(&mut app);
    }
    let first = plug(&mut app, id);
    assert_eq!(corrections_at(&mut app, &first, &feed), message());
    // The port thread ends: the sender of its events goes.
    drop(first);
    poll(&mut app);
    assert!(!app.entry().has_session());
    assert!(!app.entry().corrections.has_port());
    assert_eq!(app.entry().corrections.state, State::Connected);
    let second = plug(&mut app, id);
    assert_eq!(corrections_at(&mut app, &second, &feed), message());
}

#[test]
fn a_receiver_with_a_caster_cannot_be_removed() {
    let (mut app, a, _) = two();
    let (handle, _feed, _) = fed();
    open(&mut app, a, handle);
    assert!(!app.receivers.can_remove(a));
    app.receivers.select(a);
    app.entry_mut().corrections.disconnect(Instant::now());
    assert!(app.receivers.can_remove(a));
}

// The caster alone has no port: the window is still painted again, so that the plots
// and the ages move.
#[test]
fn a_connected_caster_alone_asks_for_new_frames() {
    let mut app = App::offline();
    let id = app.entry().id();
    let now = app.now();
    assert!(!app.receivers.poll(app.options, now).idle);
    let (handle, _feed, _) = fed();
    open(&mut app, id, handle);
    assert!(app.receivers.poll(app.options, now).idle);
}

#[test]
fn the_end_of_the_program_waits_for_no_caster_thread() {
    let mut app = App::offline();
    let id = app.entry().id();
    let (release, wait) = mpsc::channel::<()>();
    let connect = move || -> Result<Fed, rtklib2_stream::Error> {
        let _ = wait.recv_timeout(WAIT);
        Err(rtklib2_stream::Error::Io(
            std::io::ErrorKind::TimedOut.into(),
        ))
    };
    let handle = CasterHandle::spawn_with(connect, None, Box::new(|| {}));
    open(&mut app, id, handle.expect("a thread"));
    let start = Instant::now();
    drop(app);
    assert!(start.elapsed() < WAIT);
    drop(release);
}
