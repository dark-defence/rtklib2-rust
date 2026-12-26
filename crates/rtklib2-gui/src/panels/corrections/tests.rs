use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::common::{read_bytes, read_rtcm3_frames};
use crate::corrections::tests::fed;
use crate::live_spp::tests::live;
use crate::ntrip_session::CasterEvent;
use crate::ntrip_session::tests::noon_pvt;
use crate::panels::dashboard::lines_are_grey;
use crate::session::{PortCorrections, PortCounts};

fn connected() -> Corrections {
    let mut corrections = Corrections::default();
    corrections.open(fed().0);
    corrections.take(CasterEvent::Connected(Instant::now()));
    corrections
}

/// Adds a read of 10 bytes at `at`.
fn data_at(corrections: &mut Corrections, at: Instant) {
    let mut data = crate::ntrip_session::CasterData::default();
    data.reads.push_back((at, 10));
    corrections.take(CasterEvent::Data(Box::new(data)));
}

// Each state has its own shape, colour and words.
#[test]
fn each_state_has_its_mark_colour_and_words() {
    let now = Instant::now();
    let old = now + Duration::from_millis(3_001);
    let mut states = vec![state_of(&Corrections::default(), now)];
    let mut connecting = Corrections::default();
    connecting.open(fed().0);
    states.push(state_of(&connecting, now));
    let mut corrections = connected();
    states.push(state_of(&corrections, now));
    data_at(&mut corrections, now);
    states.push(state_of(&corrections, now));
    states.push(state_of(&corrections, old));
    corrections.take(CasterEvent::Ended {
        reason: "closed\u{202e}".to_owned(),
        at: now,
    });
    states.push(state_of(&corrections, now));
    let expected = [
        (Mark::Square, SolutionKind::Other, "Not connected"),
        (Mark::Diamond, SolutionKind::Float, "Connecting..."),
        (
            Mark::TriangleUp,
            SolutionKind::Float,
            "Connected, waiting for data",
        ),
        (Mark::Circle, SolutionKind::Fix, "Connected"),
        (
            Mark::TriangleUp,
            SolutionKind::Float,
            "Connected, no new data",
        ),
        (Mark::Cross, SolutionKind::Single, r"Ended: closed\u{202e}"),
    ];
    for (state, (mark, kind, words)) in states.into_iter().zip(expected) {
        assert_eq!(state, (mark, kind, words.to_owned()));
    }
}

#[test]
fn the_line_of_the_position_says_why_none_is_sent() {
    let now = Instant::now();
    let data = live(noon_pvt(), now);
    let mut corrections = connected();
    let line = |corrections: &Corrections, at: Instant| {
        let seen = Seen {
            recording: false,
            live: &data,
            receiver: None,
            now: at,
        };
        gga_text(corrections, &seen)
    };
    assert_eq!(line(&corrections, now), "Every 10 s.");
    corrections.take(CasterEvent::GgaSent(now));
    let later = now + Duration::from_millis(2_900);
    assert_eq!(line(&corrections, later), "Every 10 s. Last sent 2 s ago.");
    let old = now + Duration::from_millis(3_001);
    assert_eq!(
        line(&corrections, old),
        "No position is sent: the receiver has no fix."
    );
}

#[test]
fn the_line_of_the_receiver_counts_or_says_that_there_is_none() {
    let mut corrections = connected();
    assert_eq!(
        forward_text(&corrections),
        "Nothing is sent: the receiver is not connected."
    );
    corrections.set_port(Some(mpsc::channel().0));
    corrections.port_event(&PortCorrections::Counts(PortCounts {
        written: 4,
        waiting: 2,
        left_out: 1,
        file_bytes: 0,
    }));
    assert_eq!(
        forward_text(&corrections),
        "Sent 4 messages, waiting 2, left out 1."
    );
}

/// A connection that got the frames of the stored stream `name`.
fn with_station(name: &str) -> Corrections {
    let mut corrections = connected();
    let mut decoder = rtklib2_formats::rtcm3::Rtcm3Decoder::new();
    let frames = read_rtcm3_frames(&read_bytes(name), 4096).0;
    let mut data = crate::ntrip_session::CasterData::default();
    for frame in &frames {
        if let Ok(rtklib2_formats::rtcm3::Rtcm3Output::Station(station)) =
            decoder.decode_frame(frame)
        {
            data.station = Some(station);
        }
    }
    corrections.take(CasterEvent::Data(Box::new(data)));
    corrections
}

// The values of `station_in_b.rtcm3` by the stored list of the C program: id 4095,
// x 3404918.7259, y -4272660.6400, z 3277500.0000 m, receiver type `RECEIVER B`. The
// latitude is checked by its sign and size only: the place is near 31 degrees north and
// 51 degrees west.
#[test]
fn the_base_station_shows_what_came_and_names_what_did_not() {
    let empty = Corrections::default();
    assert_eq!(base_rows(&empty, None), None);
    let base = [3_404_918.725_9, -4_272_660.64, 3_277_500.0];
    let corrections = with_station("rtcm/station_in_b.rtcm3");
    let receiver = Some([base[0] + 3.0, base[1] + 4.0, base[2]]);
    let rows = base_rows(&corrections, receiver).expect("a station");
    let value = |i: usize| rows[i].1.as_str();
    assert_eq!(value(0), "4095");
    assert!(value(1).starts_with("lat 31."), "{}", value(1));
    assert!(value(1).contains("lon -51."), "{}", value(1));
    assert_eq!(value(3), "5.00 m");
    assert_eq!(value(5), "RECEIVER B");
    let rows = base_rows(&corrections, None).expect("a station");
    assert_eq!(rows[3].1, "no receiver position");
}

/// A connection that started at `start` and got 500 bytes 0.2 s after each of the
/// first 30 whole seconds.
fn thirty_seconds(start: Instant) -> Corrections {
    let mut corrections = Corrections::default();
    corrections.open(fed().0);
    corrections.take(CasterEvent::Connected(start));
    for second in 0..30u64 {
        let mut data = crate::ntrip_session::CasterData::default();
        let at = start + Duration::from_millis(second * 1000 + 200);
        data.reads.push_back((at, 500));
        corrections.take(CasterEvent::Data(Box::new(data)));
    }
    corrections
}

// 500 bytes each second are 500 bytes/s. The last data came at 29.2 s; 4 s later the
// line is grey.
#[test]
fn the_rate_line_gives_its_newest_value_and_stands_after_the_end() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut corrections = thirty_seconds(start);
    for range in [SHORT_RANGE, HISTORY_WINDOW] {
        let line = rate_line(&corrections, range, at(30_000));
        assert_eq!(line.newest, Some((at(29_200), 500.0)));
        assert!(!lines_are_grey([&line], at(30_000)));
        assert!(lines_are_grey([&line], at(33_201)));
    }
    corrections.take(CasterEvent::Ended {
        reason: "made-up".to_owned(),
        at: at(30_000),
    });
    let ended = rate_line(&corrections, SHORT_RANGE, at(30_000));
    assert_eq!(rate_line(&corrections, SHORT_RANGE, at(90_000)), ended);
    assert_eq!(
        rate_line(&connected(), SHORT_RANGE, at(90_000)),
        LineData::default()
    );
}
