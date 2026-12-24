//! Tests of what the window says about KML files in each of their states.

use std::io::ErrorKind;
use std::net::TcpListener;

use super::*;
use crate::kmz::tests::{archive, stored};
use crate::open::tests::waiting_reader;

/// Writes `bytes` as the file `name` of the test `case`, opens it and reads it.
fn open_bytes(app: &mut App, case: &str, name: &str, bytes: &[u8]) {
    let path = folder(case).join(name);
    std::fs::write(&path, bytes).expect("write the file");
    app.open(vec![path]);
    settle(&mut app.files, &app.ctx);
}

/// A text with everything that a note tells of.
fn noted() -> Vec<u8> {
    let long: String = "<Placemark><LineString><coordinates>-170,10 -10,10 170,10\
                        </coordinates></LineString></Placemark>"
        .repeat(200);
    let track = "<gx:Track><gx:coord>8.5 47.4</gx:coord><gx:coord>8.6 47.4</gx:coord>\
                 </gx:Track>";
    let text = format!(
        "<kml xmlns:gx=\"http://www.google.com/kml/ext/2.2\"><Document><NetworkLink/>\
         <Placemark><visibility>0</visibility><Point><altitudeMode>absolute\
         </altitudeMode><coordinates>8.5,47.4,9</coordinates></Point></Placemark>\
         <Placemark><name>X</name>{track}</Placemark>{long}</Document></kml>"
    );
    let mut bytes = text.into_bytes();
    let name = bytes
        .windows(7)
        .position(|part| part == b"<name>X")
        .expect("a name");
    bytes[name + 6] = 0xe9;
    bytes
}

const NOTES: [&str; 7] = [
    "Not shown: 1 network link",
    "Heights are not shown: the map is flat.",
    "Some letters cannot be read.",
    "2 more KML files in the archive are not opened.",
    "1 shape that the file hides is shown.",
    "1 track has no usable times and is shown as a line.",
    "The file has very long lines: a near view shows them up to 400 m off, or not at all.",
];

#[test]
fn the_notes_of_an_archive_stand_below_its_row_in_their_order() {
    let text = noted();
    let entry = |name| stored(name, &text);
    let kmz = archive(&[entry("a.kml"), entry("b.kml"), entry("c.kml")], b"");
    let mut app = kml_app("n1", &[]);
    open_bytes(&mut app, "n1", "all.kmz", &kmz);
    let text = window_text(&mut app);
    let at = NOTES.map(|note| text.find(note).unwrap_or_else(|| panic!("{note}: {text}")));
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "{at:?}");
}

#[test]
fn an_empty_first_file_of_an_archive_names_the_others() {
    let entries = [
        stored("a.kml", b"<kml><Document/></kml>"),
        stored("b.kml", b"<kml/>"),
    ];
    let mut app = kml_app("n2", &[]);
    open_bytes(&mut app, "n2", "two.kmz", &archive(&entries, b""));
    let failed = "The KML file holds nothing that the map can show. \
                  1 more KML file in the archive is not opened.";
    assert!(window_text(&mut app).contains(failed));
}

#[test]
fn no_folder_and_nothing_of_a_refused_file_is_said() {
    let mut app = kml_app("secretfolder", &[("a.kml", place(0.0, RED))]);
    let broken = "<kml><Placemark><name>SecretPlace</name><Secret></kml>";
    open_bytes(&mut app, "secretfolder", "b.kml", broken.as_bytes());
    let text = window_text(&mut app);
    assert!(text.contains("The KML file is damaged at line 1."));
    assert!(
        !text.contains("secretfolder") && !text.contains("Secret"),
        "{text}"
    );
}

#[test]
fn no_address_in_a_file_is_opened() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("set");
    let port = listener.local_addr().expect("an address").port();
    let url = format!("http://127.0.0.1:{port}/x");
    let body = format!(
        "<Style id=\"a\"><IconStyle><Icon><href>{url}</href></Icon></IconStyle></Style>\
         <NetworkLink><Link><href>{url}</href></Link></NetworkLink>\
         <Placemark><styleUrl>{url}#a</styleUrl><Point><coordinates>8.5,47.4\
         </coordinates></Point></Placemark><Folder xmlns:p=\"{url}\"/>"
    );
    let mut app = kml_app("m9", &[("a.kml", body)]);
    for _ in 0..10 {
        shapes(&mut app);
    }
    assert_eq!(dots(&mut app).len(), 1);
    let error = listener.accept().expect_err("no connection").kind();
    assert_eq!(error, ErrorKind::WouldBlock);
}

#[test]
fn tracks_alone_have_their_rows_and_a_hidden_one_is_not_drawn() {
    let track = |lat: f64, head: &str| {
        format!(
            "<Placemark>{head}<gx:Track xmlns:gx=\"g\"><when>2026-01-01T00:00:00Z</when>\
             <when>2026-01-01T00:00:01Z</when><gx:coord>8.4995 {lat}</gx:coord>\
             <gx:coord>8.5005 {lat}</gx:coord></gx:Track></Placemark>"
        )
    };
    let body = track(47.4, "") + &track(47.4002, "<visibility>0</visibility>");
    let mut app = kml_app("r6", &[("a.kml", body)]);
    shapes(&mut app);
    let shown = |app: &mut App| app.layers.kml_shown(&app.files)[0].parts.len();
    assert_eq!(shown(&mut app), 1);
    let text = window_text(&mut app);
    assert!(text.contains("Track 1") && text.contains("Track 2") && !text.contains("route"));
    let tick = spoken(&mut app, "Show Track 2 of a.kml");
    click(&mut app, tick);
    assert_eq!(shown(&mut app), 2);
}

/// The texts of a frame of the window at `size` with the rectangle and the clip
/// rectangle of each.
fn placed(
    app: &mut App,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let texts = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) if !text.galley.text().is_empty() => Some((
                text.galley.text().to_owned(),
                text.visual_bounding_rect(),
                clipped.clip_rect,
            )),
            _ => None,
        });
    texts.collect()
}

/// Nothing of the left panel reaches past its clip rectangle or the window sideways.
fn assert_not_cut(app: &mut App, size: egui::Vec2) {
    for (text, rect, clip) in placed(app, size, Vec::new()) {
        if rect.left() < 236.0 {
            assert!(
                rect.left() >= clip.left() - 0.5 && rect.right() <= clip.right() + 0.5,
                "{text}: {rect:?} {clip:?}"
            );
        }
    }
}

#[test]
fn every_state_of_a_file_fits_a_low_window_and_the_list_scrolls() {
    let small = egui::vec2(800.0, 500.0);
    let folders: String = (0..40)
        .map(|i| {
            let long = "a folder with a very long name indeed";
            format!(
                "<Folder><name>{long} {i}</name>{}</Folder>",
                place(0.0, RED)
            )
        })
        .collect();
    let (files, begun, go, _seen) = waiting_reader();
    let mut app = map_window(LAT, LON, 1_000.0);
    app.files = files;
    open_bytes(&mut app, "m8", "all.kml", &noted());
    add(
        &mut app,
        "m8",
        &[("a-file-with-a-very-long-name-of-its-own.kml", folders)],
    );
    open_bytes(&mut app, "m8", "bad.kml", b"<gpx/>");
    // One file is read and one waits.
    let waits = folder("m8").join("wait.pos");
    app.open(vec![waits, folder("m8").join("behind.kml")]);
    app.files.poll(&app.ctx);
    begun.recv().expect("the reading begins");
    app.view = View::Map;
    // The panel has its width after the first frames.
    for _ in 0..3 {
        placed(&mut app, small, Vec::new());
    }
    assert_not_cut(&mut app, small);
    let wheel = |delta| {
        vec![
            egui::Event::PointerMoved(egui::pos2(100.0, 300.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, delta),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    let window = egui::Rect::from_min_size(Pos2::ZERO, small);
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..400 {
        let texts = placed(
            &mut app,
            small,
            wheel(if step % 4 == 0 { -200.0 } else { 0.0 }),
        );
        let inside = texts
            .into_iter()
            .filter(|(_, rect, clip)| clip.contains_rect(*rect) && window.contains_rect(*rect));
        seen.extend(inside.map(|(text, ..)| text));
        assert_not_cut(&mut app, small);
    }
    for wanted in ["10 more folders", "waiting", "Cancel", "Remove", NOTES[0]] {
        assert!(seen.iter().any(|text| text.contains(wanted)), "{wanted}");
    }
    assert!(
        seen.iter()
            .any(|text| text.contains("The file is not a KML file."))
    );
    go.send(()).expect("the reader waits");
}

#[test]
fn the_tracks_past_twenty_are_drawn_with_their_one_box() {
    let track = |i: usize| {
        let lat = 47.3995 + i as f64 * 0.000_02;
        format!(
            "<Placemark><gx:Track xmlns:gx=\"g\"><when>2026-01-01T00:00:00Z</when>\
             <when>2026-01-01T00:00:01Z</when><gx:coord>8.4995 {lat}</gx:coord>\
             <gx:coord>8.5005 {lat}</gx:coord></gx:Track></Placemark>"
        )
    };
    let body: String = (0..21).map(track).collect();
    let mut app = kml_app("r7", &[("a.kml", body)]);
    shapes(&mut app);
    let shown = |app: &App| app.layers.kml_shown(&app.files)[0].parts.len();
    assert_eq!(shown(&app), 21);
    // The row of the rest lies below the window of the usual height.
    let tick = spoken_tall(&mut app, "Show 1 more track of a.kml");
    click_tall(&mut app, tick);
    assert_eq!(shown(&app), 20);
}
