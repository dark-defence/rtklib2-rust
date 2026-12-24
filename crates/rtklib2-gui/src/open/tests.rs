//! Tests of the list of files on the stored output of RTKLIB-EX in
//! `testdata/reference/`. The counts of points are the solution lines of each file.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, Weak};
use std::time::Instant;

use super::*;
use crate::kmz::TEXT_BYTES_MAX;
use crate::kmz::tests::{Part, archive, stored as stored_entry};
use crate::track::Points;

/// The path of a stored solution file.
pub(crate) fn stored(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference");
    folder.join(format!("{name}.pos"))
}

/// Polls until no file waits or is read.
pub(crate) fn settle(files: &mut Files, ctx: &egui::Context) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        files.poll(ctx);
        let busy = files
            .rows()
            .any(|row| matches!(row, Row::Waiting { .. } | Row::Reading { .. }));
        if !busy {
            return;
        }
        assert!(Instant::now() < end, "a file is still read");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The stored files of `names`, read.
pub(crate) fn opened(names: &[&str]) -> Files {
    let mut files = Files::default();
    files.add(names.iter().map(|name| stored(name)).collect());
    settle(&mut files, &egui::Context::default());
    files
}

/// The numbers of the rows.
fn numbers(files: &Files) -> Vec<u64> {
    files.rows().map(|row| row.number()).collect()
}

// Only the draw tests use these, and they are built with debug assertions.
#[cfg(debug_assertions)]
pub(crate) use large::made;

#[cfg(debug_assertions)]
mod large {
    use super::*;
    use crate::solution_file::{BadLines, Heights};
    use crate::track::TrackPoint;
    use rtklib2_core::time::Time;

    /// `count` files of `points` made-up points each: ten points a second along a line that
    /// waves, on the equator.
    pub(crate) fn made(count: usize, points: usize) -> Files {
        let mut files = Files {
            reader: Arc::new(move |path, _, _| solution(made_file(path, points))),
            ..Files::default()
        };
        files.add(
            (0..count)
                .map(|i| PathBuf::from(format!("{i}.pos")))
                .collect(),
        );
        settle(&mut files, &egui::Context::default());
        files
    }

    fn made_file(path: &Path, points: usize) -> SolutionFile {
        let midnight = Time::from_gps_week(100, 0.0).expect("a time");
        let mut all = Points::default();
        for i in 0..points {
            let wave = (i % 7) as f64;
            let time = midnight + i as f64 / 10.0;
            let ecef = [6_378_137.0 + wave, wave, 0.0];
            all.push(TrackPoint::new(Some(time), ecef, SolutionKind::Single));
        }
        SolutionFile {
            name: solution_file::file_name(path),
            places: Places::Earth {
                points: Arc::new(all),
                heights: Heights::Ellipsoid,
            },
            values: Vec::new(),
            base: None,
            step_s: Some(0.1),
            spread_m: None,
            bad: BadLines::default(),
            note: None,
        }
    }
}

/// The kind, the name and the text of each row.
fn rows(files: &Files) -> Vec<(&'static str, String, String)> {
    files
        .rows()
        .map(|row| match row {
            Row::Waiting { name, .. } => ("waiting", name.to_owned(), String::new()),
            Row::Reading { name, .. } => ("reading", name.to_owned(), String::new()),
            Row::Open(open) => (
                "open",
                open.name().to_owned(),
                open.file().places.len().to_string(),
            ),
            Row::Failed { name, text, .. } => ("failed", name.to_owned(), text.to_owned()),
            Row::Recording { name, bytes, .. } => ("recording", name.to_owned(), bytes.to_string()),
            Row::Kml(open) => {
                let prepared = open.prepared();
                let coordinates = prepared.coordinates.to_string();
                ("kml", open.name().to_owned(), coordinates)
            }
        })
        .collect()
}

fn row(kind: &'static str, name: &str, text: &str) -> (&'static str, String, String) {
    (kind, name.to_owned(), text.to_owned())
}

#[test]
fn files_are_read_one_at_a_time_in_their_order() {
    let ctx = egui::Context::default();
    let mut files = Files::default();
    files.add(vec![
        stored("rtk_gps_age"),
        stored("rtk_multi_ar_cont"),
        stored("pos_form_enu_nobase"),
    ]);
    assert_eq!(files.points(), 0);
    files.poll(&ctx);
    let kinds: Vec<_> = rows(&files).into_iter().map(|row| row.0).collect();
    assert_eq!(kinds, ["reading", "waiting", "waiting"]);
    settle(&mut files, &ctx);
    assert_eq!(
        rows(&files),
        [
            row("open", "rtk_gps_age.pos", "115"),
            row("open", "rtk_multi_ar_cont.pos", "120"),
            row("open", "pos_form_enu_nobase.pos", "5"),
        ]
    );
    assert_eq!(files.points(), 240);
    let numbers: Vec<u64> = files.open_files().map(OpenFile::number).collect();
    assert_eq!(numbers, [0, 1, 2]);
    assert!(
        files
            .open_files()
            .all(|o| o.series().times.len() == o.file().places.len())
    );
}

#[test]
fn a_bad_file_keeps_its_row_and_the_next_one_opens() {
    let mut files = Files::default();
    let folder = stored("x").parent().expect("a folder").to_path_buf();
    files.add(vec![stored("rtk_gps_age"), folder, stored("rtk_gps_kin")]);
    settle(&mut files, &egui::Context::default());
    assert_eq!(
        rows(&files),
        [
            row("open", "rtk_gps_age.pos", "115"),
            row("failed", "reference", "Not a regular file."),
            row("open", "rtk_gps_kin.pos", "120"),
        ]
    );
    assert_eq!(numbers(&files), [0, 1, 2]);
    files.stop(1);
    assert_eq!(rows(&files).len(), 2);
}

/// A list whose reader of `wait.pos` reads 4 of 10 bytes, says so, waits until the
/// sender sends, and then says how the job stood.
pub(crate) fn waiting_reader() -> (Files, Receiver<()>, Sender<()>, Receiver<bool>) {
    let (read, begun) = channel();
    let (go, wait) = channel::<()>();
    let (saw, seen) = channel();
    let wait = Mutex::new(wait);
    let files = Files {
        reader: Arc::new(move |path, limits, progress| {
            if path.ends_with("wait.pos") {
                progress.set_total(10);
                progress.add_done(4);
                read.send(()).expect("the test waits");
                wait.lock().expect("one reader").recv().expect("a word");
                saw.send(progress.is_cancelled()).expect("the test waits");
                return Err(Failure::Cancelled);
            }
            read_file(path, limits, progress)
        }),
        ..Files::default()
    };
    (files, begun, go, seen)
}

#[test]
fn the_row_of_a_file_that_is_read_says_how_far_it_is() {
    let ctx = egui::Context::default();
    let (mut files, begun, go, _seen) = waiting_reader();
    files.add(vec![PathBuf::from("wait.pos")]);
    files.poll(&ctx);
    begun.recv().expect("the work reads");
    let far: Vec<_> = files
        .rows()
        .map(|row| match row {
            Row::Reading {
                number,
                done,
                total,
                ..
            } => (number, done, total),
            _ => panic!("not read"),
        })
        .collect();
    assert_eq!(far, [(0, 4, 10)]);
    go.send(()).expect("the work waits");
    // Nobody cancelled this job, so its answer is a fault of the program.
    settle(&mut files, &ctx);
    assert_eq!(rows(&files), [row("failed", "wait.pos", FAILED_TEXT)]);
}

#[test]
fn a_cancelled_file_leaves_at_once_and_the_next_one_is_read() {
    let ctx = egui::Context::default();
    let (mut files, begun, go, seen) = waiting_reader();
    files.add(vec![PathBuf::from("wait.pos"), stored("rtk_gps_age")]);
    files.poll(&ctx);
    begun.recv().expect("the work reads");
    files.stop(0);
    // The work of the first file still waits here.
    assert_eq!(rows(&files), [row("waiting", "rtk_gps_age.pos", "")]);
    settle(&mut files, &ctx);
    assert_eq!(rows(&files), [row("open", "rtk_gps_age.pos", "115")]);
    go.send(()).expect("the work waits");
    assert_eq!(seen.recv(), Ok(true));
}

#[test]
fn a_job_without_a_result_is_a_failed_row() {
    let mut files = Files {
        reader: Arc::new(|_, _, _| panic!("made-up panic")),
        ..Files::default()
    };
    files.add(vec![PathBuf::from("x.pos")]);
    settle(&mut files, &egui::Context::default());
    assert_eq!(rows(&files), [row("failed", "x.pos", FAILED_TEXT)]);
}

/// The points of the only file of places on Earth with the number `number`.
fn points_of(files: &Files, number: u64) -> Weak<Points> {
    let open = files.open_files().find(|o| o.number() == number);
    match &open.expect("open").file().places {
        Places::Earth { points, .. } => Arc::downgrade(points),
        Places::FromBase(_) => panic!("not on Earth"),
    }
}

#[test]
fn the_same_file_twice_gets_a_number_and_a_removed_file_frees_its_points() {
    let mut files = opened(&["rtk_gps_age", "rtk_gps_age"]);
    let names = |files: &Files| -> Vec<String> {
        files.open_files().map(|o| o.name().to_owned()).collect()
    };
    assert_eq!(names(&files), ["rtk_gps_age.pos", "rtk_gps_age.pos (2)"]);
    let (first, second) = (points_of(&files, 0), points_of(&files, 1));
    files.stop(0);
    assert_eq!(names(&files), ["rtk_gps_age.pos (2)"]);
    assert_eq!(first.upgrade().map(|p| p.len()), None);
    assert_eq!(second.upgrade().map(|p| p.len()), Some(115));
    // The name that is free again comes first, and a number is never used twice.
    files.add(vec![stored("rtk_gps_age"), stored("rtk_gps_age")]);
    settle(&mut files, &egui::Context::default());
    assert_eq!(
        names(&files),
        [
            "rtk_gps_age.pos (2)",
            "rtk_gps_age.pos",
            "rtk_gps_age.pos (3)"
        ]
    );
    let numbers: Vec<u64> = files.open_files().map(OpenFile::number).collect();
    assert_eq!(numbers, [1, 2, 3]);
}

// 118 of 120 epochs are fix (98.3 %); 73 of 115 are float (63.48 %) and 42 are single
// (36.52 %).
#[test]
fn the_shares_of_the_kinds_of_a_file() {
    let files = opened(&["rtk_multi_ar_cont", "rtk_gps_age"]);
    let kinds: Vec<&str> = files.open_files().map(OpenFile::kinds).collect();
    assert_eq!(kinds, ["fix 98 %, float 2 %", "float 63 %, single 37 %"]);
    assert_eq!(shares([863_999, 0, 0, 0, 1]), "fix 100 %, other < 1 %");
    assert_eq!(shares([1, 0, 0, 199, 0]), "single 100 %, fix < 1 %");
    assert_eq!(shares([0, 0, 2, 2, 0]), "corrected 50 %, single 50 %");
}

/// The answer of a dialog that is there at once.
fn answered(paths: Option<Vec<PathBuf>>) -> Answer {
    Box::pin(std::future::ready(paths))
}

#[test]
fn the_files_of_the_dialog_join_the_list() {
    let ctx = egui::Context::default();
    let mut files = Files::default();
    files.wait_for(answered(Some(vec![
        stored("rtk_gps_age"),
        stored("rtk_gps_kin"),
    ])));
    assert!(files.asking());
    settle(&mut files, &ctx);
    assert!(!files.asking());
    assert_eq!(files.points(), 235);
    assert_eq!(files.note(), None);
}

#[test]
fn a_dialog_that_gives_no_file_says_why_only_on_linux() {
    let ctx = egui::Context::default();
    for nothing in [None, Some(Vec::new())] {
        for (linux, note) in [(true, Some(NO_DIALOG_TEXT)), (false, None)] {
            let mut files = Files::default();
            files.wait_for(answered(nothing.clone()));
            files.poll_dialog(&ctx, linux);
            assert!(!files.asking());
            assert_eq!(rows(&files), []);
            assert_eq!(files.note(), note);
            // The text goes at the next try.
            files.wait_for(Box::pin(std::future::pending()));
            files.poll_dialog(&ctx, linux);
            assert!(files.asking());
            assert_eq!(files.note(), None);
        }
    }
}

// The whole text, as one line without the line breaks of the code.
#[test]
fn the_text_about_a_missing_dialog() {
    assert_eq!(
        NO_DIALOG_TEXT,
        "No file chosen. If no window opened, install xdg-desktop-portal with a backend \
         for your desktop, or zenity, or start the program with the file name."
    );
}

/// Polls until `count` files are open or failed.
fn finish(files: &mut Files, ctx: &egui::Context, count: usize) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        files.poll(ctx);
        let finished = rows(files)
            .iter()
            .filter(|row| row.0 == "open" || row.0 == "failed")
            .count();
        if finished >= count {
            return;
        }
        assert!(Instant::now() < end, "no file ends");
        std::thread::sleep(Duration::from_millis(1));
    }
}

// Each read waits for a word, so that each end is seen on its own.
#[test]
fn the_rows_keep_the_order_of_the_added_files_while_they_end() {
    let ctx = egui::Context::default();
    let folder = stored("x").parent().expect("a folder").to_path_buf();
    let age = ("open", "rtk_gps_age.pos", "115");
    let bad = ("failed", "reference", "Not a regular file.");
    for [first, second] in [[bad, age], [age, bad]] {
        let (go, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let mut files = Files {
            reader: Arc::new(move |path, limits, progress| {
                wait.lock().expect("one reader").recv().expect("a word");
                read_file(path, limits, progress)
            }),
            ..Files::default()
        };
        let path = |row: (&str, &str, &str)| match row.0 {
            "open" => stored("rtk_gps_age"),
            _ => folder.clone(),
        };
        files.add(vec![path(first), path(second), stored("rtk_gps_kin")]);
        let first = row(first.0, first.1, first.2);
        let second = row(second.0, second.1, second.2);
        go.send(()).expect("the work waits");
        finish(&mut files, &ctx, 1);
        assert_eq!(
            rows(&files),
            [
                first.clone(),
                row("reading", &second.1, ""),
                row("waiting", "rtk_gps_kin.pos", ""),
            ]
        );
        go.send(()).expect("the work waits");
        finish(&mut files, &ctx, 2);
        assert_eq!(
            rows(&files),
            [
                first.clone(),
                second.clone(),
                row("reading", "rtk_gps_kin.pos", ""),
            ]
        );
        go.send(()).expect("the work waits");
        finish(&mut files, &ctx, 3);
        assert_eq!(
            rows(&files),
            [first, second, row("open", "rtk_gps_kin.pos", "120")]
        );
    }
}

/// A new folder of this run for the made-up files of the test `case`.
fn folder(case: &str) -> PathBuf {
    let name = format!("rtklib2-kinds-{case}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).expect("make the folder");
    folder
}

fn file_of(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, bytes).expect("write the file");
    path
}

/// A made-up KML file of `count` places.
fn places_kml(count: usize) -> Vec<u8> {
    let point = "<Placemark><Point><coordinates>8.5,47.4</coordinates></Point></Placemark>";
    format!("<kml><Document>{}</Document></kml>", point.repeat(count)).into_bytes()
}

/// An archive with `text` stored as its only entry `name`.
fn packed(name: &'static str, text: &[u8]) -> Vec<u8> {
    archive(&[stored_entry(name, text)], b"")
}

// The content says the kind: an archive, XML, or neither, whatever the name says.
#[test]
fn what_a_file_holds_says_its_kind() {
    let folder = folder("content");
    let kml = places_kml(1);
    let pos = std::fs::read(stored("rtk_gps_age")).expect("the stored file");
    let mut marked = b"\xEF\xBB\xBF \r\n".to_vec();
    marked.extend(&kml);
    let mut files = Files::default();
    files.add(vec![
        file_of(&folder, "a.kml", &kml),
        file_of(&folder, "a.kmz", &packed("doc.kml", &kml)),
        file_of(&folder, "a.txt", &kml),
        file_of(&folder, "b.kml", &pos),
        file_of(&folder, "c.pos", &marked),
    ]);
    settle(&mut files, &egui::Context::default());
    assert_eq!(
        rows(&files),
        [
            row("kml", "a.kml", "1"),
            row("kml", "a.kmz", "1"),
            row("kml", "a.txt", "1"),
            row("open", "b.kml", "115"),
            row("kml", "c.pos", "1"),
        ]
    );
    assert_eq!((files.open_count(), files.points()), (5, 119));
    assert_eq!(files.open_files().count(), 1);
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

/// The text of the only failed row of a list that reads `bytes`.
fn refusal(folder: &Path, bytes: &[u8]) -> String {
    let mut files = Files::default();
    files.add(vec![
        file_of(folder, "bad.kml", bytes),
        stored("rtk_gps_age"),
    ]);
    settle(&mut files, &egui::Context::default());
    let all = rows(&files);
    assert_eq!(all[1], row("open", "rtk_gps_age.pos", "115"));
    assert_eq!(all[0].0, "failed", "{}", all[0].0);
    files.stop(0);
    assert_eq!(rows(&files).len(), 1);
    all[0].2.clone()
}

#[test]
fn each_refusal_of_a_kmz_or_kml_file_is_a_failed_row() {
    let folder = folder("refusals");
    let kml = places_kml(1);
    let entry = || stored_entry("doc.kml", &kml);
    let password = archive(
        &[Part {
            flags: 1,
            ..entry()
        }],
        b"",
    );
    let method = archive(
        &[Part {
            method: 99,
            ..entry()
        }],
        b"",
    );
    let size = TEXT_BYTES_MAX as u32 + 1;
    let large = archive(&[Part { size, ..entry() }], b"");
    let deep = format!("<kml>{}", "<a>".repeat(64));
    let marks = format!("<kml>{}", "<".repeat(4_000_000));
    let address = format!("<kml xmlns:a=\"{}\"/>", "a".repeat(201));
    // A ring that goes to and fro: more than a million points even with pieces of
    // 128 km.
    let ring: String = (0..5_556)
        .map(|i| {
            let longitude = if i % 2 == 0 { -90 } else { 90 };
            format!("{longitude},{} ", f64::from(i) / 2_000.0)
        })
        .collect();
    let long = format!(
        "<kml><Placemark><Polygon><outerBoundaryIs><LinearRing><coordinates>{ring}\
         </coordinates></LinearRing></outerBoundaryIs></Polygon></Placemark></kml>"
    );
    for (bytes, text) in [
        (
            b"PK\x03\x04 not an archive".to_vec(),
            "The KMZ file is damaged.",
        ),
        (packed("a.txt", &kml), "The KMZ file holds no KML file."),
        (password, "The KMZ file is protected with a password."),
        (
            method,
            "The KMZ file is packed in a way that the program cannot read.",
        ),
        (large, "The KML text is larger than 64 MB."),
        (
            deep.into_bytes(),
            "The KML file is nested deeper than 64 levels.",
        ),
        (marks.into_bytes(), "The KML file has too many elements."),
        (
            address.into_bytes(),
            "The KML file has a namespace address that is too long.",
        ),
        (
            b"<!DOCTYPE kml><kml/>".to_vec(),
            "The KML file has a document type (DTD), which the program does not read.",
        ),
        (
            b"\xFF\xFE<\0".to_vec(),
            "The KML text is in UTF-16; save it as UTF-8.",
        ),
        (b"<gpx/>".to_vec(), "The file is not a KML file."),
        (
            b"<kml/>".to_vec(),
            "The KML file holds nothing that the map can show.",
        ),
        (
            b"<kml>\n<Document>\n".to_vec(),
            "The KML file is damaged at line 2.",
        ),
        (
            long.into_bytes(),
            "The lines and borders of the file are too long to draw.",
        ),
    ] {
        assert_eq!(refusal(&folder, &bytes), text);
    }
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

#[test]
fn a_cancelled_read_of_each_kind_says_nothing() {
    let folder = folder("cancel");
    let kml = places_kml(1);
    let progress = Progress::default();
    progress.cancel();
    for path in [
        file_of(&folder, "a.kml", &kml),
        file_of(&folder, "a.kmz", &packed("doc.kml", &kml)),
        stored("rtk_gps_age"),
    ] {
        let result = read_file(&path, Limits::of_program(0), &progress);
        assert!(matches!(result, Err(Failure::Cancelled)), "{path:?}");
    }
    let mut files = Files::default();
    files.add(vec![stored("rtk_gps_age"), folder.join("a.kml")]);
    files.poll(&egui::Context::default());
    files.stop(1);
    settle(&mut files, &egui::Context::default());
    assert_eq!(rows(&files), [row("open", "rtk_gps_age.pos", "115")]);
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

#[test]
fn coordinates_of_kml_files_count_as_open_points() {
    let folder = folder("open-points");
    let three = "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns\n\
                 2026/01/01 12:00:00.000 47.4 8.5 10.0 5 8\n\
                 2026/01/01 12:00:01.000 47.4 8.5 10.0 5 8\n\
                 2026/01/01 12:00:02.000 47.4 8.5 10.0 5 8\n";
    let three = file_of(&folder, "three.pos", three.as_bytes());
    let refused = "Too many points: the limit for all open files is 5.";
    for (count, expected) in [
        (2, row("kml", "a.kml", "2")),
        (3, row("failed", "a.kml", refused)),
    ] {
        let mut files = Files {
            points_max: 5,
            ..Files::default()
        };
        let kml = file_of(&folder, "a.kml", &places_kml(count));
        files.add(vec![three.clone(), kml]);
        settle(&mut files, &egui::Context::default());
        assert_eq!(rows(&files)[1], expected);
        // The KML file takes room from the next solution file.
        files.add(vec![three.clone()]);
        settle(&mut files, &egui::Context::default());
        assert_eq!(rows(&files)[2], row("failed", "three.pos (2)", refused));
    }
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

#[test]
fn a_file_with_over_a_million_coordinates_is_refused() {
    let folder = folder("coordinates");
    let tuples = "8.5,47.4 ".repeat(1_000_001);
    let text = format!(
        "<kml><Placemark><LineString><coordinates>{tuples}</coordinates></LineString>\
         </Placemark></kml>"
    );
    let mut files = Files::default();
    files.add(vec![file_of(&folder, "a.kml", text.as_bytes())]);
    settle(&mut files, &egui::Context::default());
    let text = "The file has more than 1,000,000 coordinates.";
    assert_eq!(rows(&files), [row("failed", "a.kml", text)]);
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

#[test]
fn a_kml_file_that_is_too_large_is_refused_before_it_is_read() {
    let folder = folder("large");
    let path = file_of(&folder, "large.kml", b"<kml>");
    let file = std::fs::File::options().write(true).open(&path);
    let file = file.expect("open the file");
    file.set_len(TEXT_BYTES_MAX as u64 + 1)
        .expect("grow the file");
    let progress = Progress::default();
    let result = read_file(&path, Limits::of_program(0), &progress);
    assert!(matches!(result, Err(Failure::Message(text)) if text.ends_with("64 MB.")));
    assert_eq!(progress.done(), 0, "bytes were read");
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

/// A made-up message of a receiver.
fn message_bytes() -> Vec<u8> {
    rtklib2_formats::ubx::Frame::poll(0x0a, 0x04).to_bytes()
}

// The content says what a file is, not its name: a message of a receiver makes it a
// recording, also behind other text and in a file that starts like XML.
#[test]
fn a_file_with_a_message_of_a_receiver_is_a_recording() {
    let folder = std::env::temp_dir().join(format!("rtklib2-gui-kinds-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let log = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/raw/ubx_20080526.ubx"),
    )
    .expect("the public log");
    let lines = "$GNGGA,,,,,,0,00,,,M,,M,,*66\r\n".repeat(400);
    assert!(lines.len() > 10_000);
    let late = [lines.into_bytes(), message_bytes()].concat();
    let cut = [b"<".to_vec(), message_bytes()].concat();
    let solution = std::fs::read(stored("rtk_gps_age")).expect("a file");
    let text = b"no message and no solution\n".to_vec();
    for (name, bytes) in [
        ("x.pos", &log),
        ("late.ubx", &late),
        ("cut.bin", &cut),
        ("x.ubx", &solution),
        ("empty.ubx", &Vec::new()),
        ("text.UBX", &text),
        ("text.pos", &text),
    ] {
        std::fs::write(folder.join(name), bytes).expect("a test file");
    }
    let names = [
        "x.pos",
        "late.ubx",
        "cut.bin",
        "x.ubx",
        "empty.ubx",
        "text.UBX",
        "text.pos",
    ];
    let mut files = Files::default();
    files.add(names.map(|name| folder.join(name)).into());
    settle(&mut files, &egui::Context::default());
    assert_eq!(
        rows(&files),
        [
            row("recording", "x.pos", &log.len().to_string()),
            row("recording", "late.ubx", &late.len().to_string()),
            row("recording", "cut.bin", &cut.len().to_string()),
            row("open", "x.ubx", "115"),
            row("failed", "empty.ubx", NO_FRAME_TEXT),
            row("failed", "text.UBX", NO_FRAME_TEXT),
            row(
                "failed",
                "text.pos",
                "Not a solution file. Line 1: week and time of week do not parse",
            ),
        ]
    );
    // A recording is no open file of the map or of the plots.
    assert_eq!((files.open_count(), files.points()), (1, 115));
    let numbers = numbers(&files);
    let of_first = files.recording_path(numbers[0]).expect("a path");
    assert!(of_first.is_absolute() && of_first.ends_with("x.pos"));
    assert_eq!(files.recording_path(numbers[3]), None);
    std::fs::remove_dir_all(&folder).expect("removed");
}

#[test]
fn the_names_of_the_added_files_say_which_view_fits() {
    let added = |names: &[&str]| {
        let mut files = Files::default();
        files.add(names.iter().map(PathBuf::from).collect());
        files.added()
    };
    assert_eq!(added(&["a.ubx", "b.UBX"]), Added::Recordings);
    assert_eq!(added(&["a.ubx", "b.pos"]), Added::Other);
    assert_eq!(added(&["b.pos"]), Added::Other);
    assert_eq!(added(&["a.ubx", "b.kmz"]), Added::Kml);
}

/// Each file of other programs under `testdata/kml/` in the order of the names,
/// with its coordinates or the reason for its refusal.
#[test]
fn the_files_of_other_programs_are_rows_with_places_or_a_reason() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/kml");
    let cases = [
        (
            "libkml/100_nested_folders.kml",
            "failed",
            "The KML file is nested deeper than 64 levels.",
        ),
        ("libkml/bad-pk-data.kmz", "kml", "1"),
        ("libkml/badcoords.kml", "kml", "4"),
        (
            "libkml/billion.kml",
            "failed",
            "The KML file has a document type (DTD), which the program does not read.",
        ),
        ("libkml/ge-point.kml", "kml", "1"),
        ("libkml/gnis-ak-first-101.kml", "kml", "101"),
        ("libkml/kmlsamples.kml", "kml", "182"),
        (
            "libkml/multikml-nodoc.kmz",
            "failed",
            "The file is not a KML file.",
        ),
        (
            "libkml/nokml.kmz",
            "failed",
            "The KMZ file holds no KML file.",
        ),
        ("libkml/old_schema_example.kml", "kml", "1"),
        ("pos_form_llh.kml", "kml", "21"),
    ];
    let mut files = Files::default();
    files.add(cases.iter().map(|case| folder.join(case.0)).collect());
    settle(&mut files, &egui::Context::default());
    let expected: Vec<_> = cases
        .iter()
        .map(|&(path, kind, text)| row(kind, path.rsplit('/').next().unwrap_or(path), text))
        .collect();
    assert_eq!(rows(&files), expected);
    let coordinates: usize = files.kml_files().map(|f| f.prepared().coordinates).sum();
    assert_eq!(coordinates, 311);
}
