use std::sync::mpsc;
use std::time::Duration;

use rtklib2_core::sat::{Satellite, System};
use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav_sat::NavSat;

use super::satellites::{rows, spoken};
use super::timeline::{left_out_text, one_per_column};
use super::*;
use crate::common::{read_bytes, read_rtcm3_frames};
use crate::corrections::tests::fed;
use crate::live_spp::tests::live;
use crate::message::Latest;
use crate::ntrip_session::CasterEvent;
use crate::ntrip_session::tests::noon_pvt;
use crate::panels::dashboard::lines_are_grey;
use crate::panels::{STALE_COLOR, system_color};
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

/// The names that a screen reader gets for the pictures of the line of the state.
fn mark_names(corrections: &Corrections, now: Instant) -> Vec<String> {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        state_line(ui, corrections, now);
    });
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == egui::Role::Image)
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect()
}

// Each state has its own shape, colour and words; the words name the mark.
#[test]
fn each_state_has_its_mark_colour_and_words() {
    let now = Instant::now();
    let old = now + Duration::from_millis(3_001);
    let seen =
        |corrections: &Corrections, at| (state_of(corrections, at), mark_names(corrections, at));
    let mut states = vec![seen(&Corrections::default(), now)];
    let mut connecting = Corrections::default();
    connecting.open(fed().0);
    states.push(seen(&connecting, now));
    let mut corrections = connected();
    states.push(seen(&corrections, now));
    data_at(&mut corrections, now);
    states.push(seen(&corrections, now));
    states.push(seen(&corrections, old));
    corrections.take(CasterEvent::Ended {
        reason: "closed\u{202e}".to_owned(),
        at: now,
    });
    states.push(seen(&corrections, now));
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
    assert_eq!(states.len(), expected.len());
    for ((state, names), (mark, kind, words)) in states.into_iter().zip(expected) {
        assert_eq!(state, (mark, kind, words.to_owned()));
        assert_eq!(names, [words]);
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
            age_limit_is_zero: false,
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
    let gone = "No position is sent: the caster is not connected.";
    corrections.take(CasterEvent::Ended {
        reason: "made-up".to_owned(),
        at: now,
    });
    assert_eq!(line(&corrections, now), gone);
    assert_eq!(line(&Corrections::default(), now), gone);
    let mut connecting = Corrections::default();
    connecting.open(fed().0);
    assert_eq!(line(&connecting, old), gone);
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
    // The waiting messages still go out after the caster has ended.
    corrections.take(CasterEvent::Ended {
        reason: "made-up".to_owned(),
        at: Instant::now(),
    });
    assert_eq!(
        forward_text(&corrections),
        "Sent 4 messages, waiting 2, left out 1."
    );
    corrections.port_event(&PortCorrections::Counts(PortCounts {
        written: 6,
        waiting: 0,
        left_out: 1,
        file_bytes: 0,
    }));
    let gone = "Nothing is sent: the caster is not connected.";
    assert_eq!(forward_text(&corrections), gone);
    let mut connecting = Corrections::default();
    connecting.open(fed().0);
    connecting.set_port(Some(mpsc::channel().0));
    assert_eq!(forward_text(&connecting), gone);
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
// x 3404918.7259, y -4272660.6400, z 3277500.0000 m, antenna height 1.2345 m, receiver
// type `RECEIVER B`. Latitude, longitude and height on the WGS 84 ellipsoid (a
// 6378137 m, f 1/298.257223563) were worked out apart from the program, by the usual
// iteration for the latitude. The antenna height is not part of the height.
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
    assert_eq!(value(1), "lat 31.1295159 deg, lon -51.4483678 deg");
    assert_eq!(value(2), "-1341.741");
    assert_eq!(value(3), "5.00 m");
    assert_eq!(value(4), "ANTENNA TYPE TEXT OF 31 BYTES..");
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

/// The shapes of the view after three frames in a window of `size` points, seen at
/// `now`.
fn shapes_of(corrections: &mut Corrections, size: egui::Vec2, now: Instant) -> Vec<egui::Shape> {
    view_shapes(corrections, &LiveData::default(), size, now)
}

/// [`shapes_of`] with the data `live` of the receiver.
fn view_shapes(
    corrections: &mut Corrections,
    live: &LiveData,
    size: egui::Vec2,
    now: Instant,
) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let seen = Seen {
                recording: false,
                live,
                receiver: None,
                age_limit_is_zero: false,
                now,
            };
            show(ui, corrections, &seen);
        });
        output.textures_delta.clear();
        shapes = output.shapes.into_iter().map(|c| c.shape).collect();
    }
    shapes
}

/// All shapes, with those of lists among them.
fn flat(shapes: &[egui::Shape]) -> Vec<&egui::Shape> {
    let mut all = Vec::new();
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => all.extend(flat(inner)),
            one => all.push(one),
        }
    }
    all
}

/// The x places of the ticks of the timeline.
fn ticks(shapes: &[egui::Shape]) -> Vec<f32> {
    flat(shapes)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == LINE_COLOR && stroke.width == 1.5 =>
            {
                Some(points[0].x)
            }
            _ => None,
        })
        .collect()
}

/// The left and right edge of the frames of the plots: the wide rectangles that have
/// the fill of a plot.
fn frames(shapes: &[egui::Shape]) -> Vec<(f32, f32)> {
    let fill = egui::Visuals::dark().extreme_bg_color;
    flat(shapes)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == fill && rect.rect.width() > 300.0 => {
                Some((rect.rect.left(), rect.rect.right()))
            }
            _ => None,
        })
        .collect()
}

/// A connection that started at `start` and got `bytes` bytes and a message 1004
/// 0.2 s after each whole second to 120 s, but the one of `missing`.
fn two_minutes(start: Instant, bytes: usize, missing: u64) -> Corrections {
    let mut corrections = Corrections::default();
    corrections.open(fed().0);
    corrections.take(CasterEvent::Connected(start));
    let mut data = crate::ntrip_session::CasterData::default();
    for second in (0..120).filter(|&second| second != missing) {
        let at = start + Duration::from_millis(second * 1000 + 200);
        data.reads.push_back((at, bytes));
        data.messages.push_back((at, 1004));
    }
    corrections.take(CasterEvent::Data(Box::new(data)));
    corrections
}

// 119 arrivals: one step between two ticks is twice as long, at the missing second
// 60. The frames of the two plots stand in line, also with a rate of 7 digits.
#[test]
fn the_timeline_has_a_hole_and_stands_in_line_with_the_rate() {
    let start = Instant::now();
    for bytes in [500, 9_000_000] {
        let mut corrections = two_minutes(start, bytes, 60);
        let now = start + Duration::from_secs(120);
        let shapes = shapes_of(&mut corrections, egui::vec2(520.0, 2000.0), now);
        let frames = frames(&shapes);
        assert_eq!(frames.len(), 2, "{frames:?}");
        assert!((frames[0].0 - frames[1].0).abs() < 0.5, "{frames:?}");
        assert!((frames[0].1 - frames[1].1).abs() < 0.5, "{frames:?}");
        let places = ticks(&shapes);
        assert_eq!(places.len(), 119);
        let steps: Vec<f32> = places.windows(2).map(|w| w[1] - w[0]).collect();
        let step = (places[118] - places[0]) / 119.0;
        let long: Vec<usize> = (0..steps.len())
            .filter(|&i| steps[i] > 1.5 * step)
            .collect();
        assert_eq!(long, [59], "{step}");
        // The number of the row stands at the timeline and in the table.
        let numbers = flat(&shapes).into_iter().filter(
            |shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == "1004"),
        );
        assert_eq!(numbers.count(), 2);
    }
}

#[test]
fn many_message_numbers_give_bounded_rows_and_ticks() {
    let start = Instant::now();
    let mut corrections = two_minutes(start, 10, 200);
    let mut data = crate::ntrip_session::CasterData::default();
    for number in 0..4096 {
        data.messages
            .push_back((start + Duration::from_secs(120), number));
    }
    for i in 0..2000 {
        let at = start + Duration::from_millis(120_000 + i * 50);
        data.messages.push_back((at, 0));
    }
    // Fresh data: the ticks are not grey.
    data.reads.push_back((start + Duration::from_secs(220), 1));
    corrections.take(CasterEvent::Data(Box::new(data)));
    let now = start + Duration::from_secs(220);
    let size = egui::vec2(520.0, 3000.0);
    let shapes = shapes_of(&mut corrections, size, now);
    let count = ticks(&shapes).len();
    assert!(count > 0 && count <= 16 * 520, "{count}");
    let text: String = flat(&shapes)
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(format!("{}\n", text.galley.text())),
            _ => None,
        })
        .collect();
    // 4096 numbers, 1004 among them, and rows for 16.
    assert!(
        text.contains("4080 more message numbers have no row."),
        "{text}"
    );
    assert_eq!(
        left_out_text(2),
        "2 more message numbers have no row. The table below counts them."
    );
}

// Two places in one column of pixels give one tick.
#[test]
fn at_most_one_tick_stands_in_a_column() {
    let places = [1.0, 1.2, 1.4, 2.0, 5.5];
    assert_eq!(one_per_column(places.into_iter(), 1.0), [1.0, 2.0, 5.5]);
    assert_eq!(one_per_column(places.into_iter(), 10.0), places);
}

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).expect("a satellite")
}

/// A NAV-SAT of G05 with a signal and G09 without one (UBX-22008968 R01, 3.15.16:
/// 8 bytes and 12 for each satellite, version 1 at offset 4, numSvs at 5).
fn nav_sat(at: Instant) -> Latest<NavSat> {
    let mut payload = vec![0u8; 8 + 12 * 2];
    payload[4] = 1;
    payload[5] = 2;
    for (index, (sv, cno)) in [(5u8, 40u8), (9, 0)].into_iter().enumerate() {
        payload[9 + 12 * index] = sv;
        payload[10 + 12 * index] = cno;
    }
    let value = NavSat::from_payload(&payload).expect("the payload decodes");
    Latest { value, at }
}

// Of G05, G09 and G12 of the base only G05 is filled: the receiver has no signal of
// G09 and does not report G12.
#[test]
fn the_satellites_are_compared_with_those_of_the_receiver() {
    let start = Instant::now();
    let mut corrections = connected();
    let data = crate::ntrip_session::CasterData {
        satellites: Some(crate::ntrip_session::BaseSatellites {
            satellites: vec![gps(12), gps(5), gps(9)],
            at: start,
        }),
        ..Default::default()
    };
    corrections.take(CasterEvent::Data(Box::new(data)));
    let mut live = LiveData {
        sat: Some(nav_sat(start)),
        ..LiveData::default()
    };
    let texts = |live: &LiveData, now: Instant, corrections: &mut Corrections| {
        let shapes = view_shapes(corrections, live, egui::vec2(800.0, 2000.0), now);
        flat(&shapes)
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => Some(format!("{}\n", text.galley.text())),
                _ => None,
            })
            .collect::<String>()
    };
    let drawn = texts(&live, start, &mut corrections);
    for text in [
        "Satellites from the base",
        "Newest set 0.0 s ago",
        "GPS: 3 from the base, 1 also at the receiver",
        "G05",
        "base and receiver",
        "base only",
    ] {
        assert!(drawn.contains(text), "{text}:\n{drawn}");
    }
    let later = start + Duration::from_secs(4);
    for stale in [true, false] {
        if !stale {
            live.sat = None;
        }
        let drawn = texts(&live, later, &mut corrections);
        assert!(drawn.contains("GPS: 3 from the base\n"), "{drawn}");
        assert!(drawn.contains("No comparison: the receiver reports no satellites."));
        assert!(!drawn.contains("base only"));
    }
    let row = &rows(&[gps(12), gps(5)], Some(&[gps(5)]))[0];
    assert_eq!(row.satellites, [(gps(5), true), (gps(12), false)]);
    assert_eq!(spoken(gps(5), Some(true)), "G05, base and receiver");
    assert_eq!(spoken(gps(5), Some(false)), "G05, base only");
    assert_eq!(spoken(gps(5), None), "G05");
}

#[test]
fn without_a_set_the_part_says_so() {
    let mut corrections = connected();
    let shapes = view_shapes(
        &mut corrections,
        &LiveData::default(),
        egui::vec2(800.0, 2000.0),
        Instant::now(),
    );
    let none = flat(&shapes).iter().any(|shape| {
        matches!(shape, egui::Shape::Text(text)
            if text.galley.text() == "No satellites from the base yet")
    });
    assert!(none);
}

// Grey means old data: the line of a file that is written or saved is not grey.
#[test]
fn the_line_of_a_file_is_not_grey() {
    let path = std::path::PathBuf::from("rtcm_a.rtcm3");
    let files = [
        FileState::Recording {
            path: path.clone(),
            bytes: 1,
        },
        FileState::Saved { path, bytes: 1 },
    ];
    for file in files {
        let mut corrections = connected();
        corrections.file = file;
        let size = egui::vec2(800.0, 2000.0);
        let shapes = shapes_of(&mut corrections, size, Instant::now());
        let lines: Vec<_> = flat(&shapes)
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text().contains("rtcm_a") => {
                    Some(text.galley.job.sections[0].format.color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 1);
        assert_ne!(lines[0], STALE_COLOR);
    }
}

// A caster can send 4096 message numbers: the table draws only the rows in view, and
// each row stays reachable by the scroll.
#[test]
fn the_table_of_messages_draws_only_the_rows_in_view() {
    let now = Instant::now();
    let mut corrections = connected();
    let mut data = crate::ntrip_session::CasterData::default();
    data.messages.extend((0..4096).map(|number| (now, number)));
    corrections.take(CasterEvent::Data(Box::new(data)));
    // egui paints no label out of view, so the widgets are counted: a screen reader
    // gets each one that was made.
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut drawn = Vec::new();
    let mut widgets = 0;
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            messages(ui, &corrections, now);
        });
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.expect("an update");
        widgets = update.nodes.len();
        let shapes: Vec<_> = output.shapes.into_iter().map(|c| c.shape).collect();
        drawn = flat(&shapes)
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
    }
    let has = |text: &str| drawn.iter().any(|one| one == text);
    assert!(has("Message") && has("0") && has("5"), "{drawn:?}");
    assert!(!has("100") && !has("4095"), "{drawn:?}");
    assert!(widgets < 200, "{widgets}");
}

// Each text of the caster that the pointer shows is escaped.
#[test]
fn the_hover_text_of_a_row_is_escaped() {
    let line = "STR;MOUNT;\u{202e}City;RTCM;\u{202e}1004;2;GPS;\u{202e}NET;XXX;10.00;20.00;\
                1;0;gen;none;B;N;9600;\r\nENDSOURCETABLE\r\n";
    let rows = rtklib2_formats::ntrip::parse_source_table(line).expect("a row");
    let expected = "\\u{202e}City\n\\u{202e}1004\n\\u{202e}NET";
    assert_eq!(row_hover(&rows[0]), expected);
}

// 16 numbers, each every 0.1 s for 120 s, are 19,200 arrivals in the range: without
// one tick for each column of pixels there would be as many ticks.
#[test]
fn the_drawn_timeline_has_at_most_one_tick_in_a_column() {
    let start = Instant::now();
    let mut corrections = Corrections::default();
    corrections.open(fed().0);
    corrections.take(CasterEvent::Connected(start));
    let mut data = crate::ntrip_session::CasterData::default();
    for step in 0..1200 {
        let at = start + Duration::from_millis(step * 100);
        data.reads.push_back((at, 1));
        data.messages.extend((0..16).map(|number| (at, number)));
    }
    corrections.take(CasterEvent::Data(Box::new(data)));
    let now = start + Duration::from_secs(120);
    let shapes = shapes_of(&mut corrections, egui::vec2(520.0, 3000.0), now);
    let (left, right) = frames(&shapes)[0];
    let columns = (right - left).ceil() as usize + 1;
    let count = ticks(&shapes).len();
    assert!(
        count > 16 * 300 && count <= 16 * columns,
        "{count} {columns}"
    );
}

/// The x places of the marks of GPS satellites in the colour of the system: filled
/// discs and outlines.
fn gps_marks(shapes: &[egui::Shape]) -> (Vec<f32>, Vec<f32>) {
    let color = system_color(Some(System::Gps));
    let (mut filled, mut outline) = (Vec::new(), Vec::new());
    for shape in flat(shapes) {
        if let egui::Shape::Circle(circle) = shape {
            if circle.fill == color {
                filled.push(circle.center.x);
            } else if circle.fill == egui::Color32::TRANSPARENT && circle.stroke.color == color {
                outline.push(circle.center.x);
            }
        }
    }
    (filled, outline)
}

// G05 has a filled mark, G09 and G12 have outlines, and a screen reader is told so.
#[test]
fn only_a_satellite_of_both_is_drawn_filled() {
    let start = Instant::now();
    let mut corrections = connected();
    let data = crate::ntrip_session::CasterData {
        satellites: Some(crate::ntrip_session::BaseSatellites {
            satellites: vec![gps(12), gps(5), gps(9)],
            at: start,
        }),
        ..Default::default()
    };
    corrections.take(CasterEvent::Data(Box::new(data)));
    let live = LiveData {
        sat: Some(nav_sat(start)),
        ..LiveData::default()
    };
    let shapes = view_shapes(&mut corrections, &live, egui::vec2(800.0, 2000.0), start);
    let (filled, outline) = gps_marks(&shapes);
    assert_eq!(
        (filled.len(), outline.len()),
        (1, 2),
        "{filled:?} {outline:?}"
    );
    assert!(outline.iter().all(|&x| x > filled[0]), "G05 stands first");

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        satellites::show(ui, &corrections.received, &live, start);
    });
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    let names: Vec<&str> = update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == egui::Role::Image)
        .filter_map(|(_, node)| node.label())
        .collect();
    for name in ["G05, base and receiver", "G09, base only", "G12, base only"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
}
