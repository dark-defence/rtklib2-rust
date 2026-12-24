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
