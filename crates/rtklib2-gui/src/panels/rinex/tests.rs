//! Drawing tests of the window of RINEX files: no window of the system, no receiver.
//! The recordings and the results are made up.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use rtklib2_core::time::Time;
use rtklib2_stream::rinex_files::{RINEX_FILES, default_names};

use super::*;
use crate::rinex::Row;

/// The sizes of the window of the program.
const SCREENS: [egui::Vec2; 2] = [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)];

/// Frames until the window has its size: the first one only measures it.
const FRAMES: usize = 3;

/// A text shape of a frame: the text, where it is, and what part of it can be seen.
struct Placed {
    text: String,
    rect: egui::Rect,
    clip: egui::Rect,
}

fn collect(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<Placed>) {
    match shape {
        egui::Shape::Text(text) => out.push(Placed {
            text: text.galley.text().to_owned(),
            rect: text.galley.rect.translate(text.pos.to_vec2()),
            clip,
        }),
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect(shape, clip, out);
            }
        }
        _ => (),
    }
}

fn frame(
    ctx: &egui::Context,
    size: egui::Vec2,
    window: &mut RinexWindow,
    events: Vec<egui::Event>,
) -> (Vec<Placed>, Option<egui::Rect>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..egui::RawInput::default()
    };
    let mut rect = None;
    let mut output = ctx.run_ui(input, |ui| rect = window.show(ui.ctx()));
    output.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        collect(&clipped.shape, clipped.clip_rect, &mut texts);
    }
    (texts, rect)
}

/// Draws until the window is settled.
fn draw(
    ctx: &egui::Context,
    size: egui::Vec2,
    window: &mut RinexWindow,
) -> (Vec<Placed>, Option<egui::Rect>) {
    for _ in 1..FRAMES {
        frame(ctx, size, window, Vec::new());
    }
    frame(ctx, size, window, Vec::new())
}

fn all_text(texts: &[Placed]) -> String {
    texts
        .iter()
        .map(|placed| placed.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn find<'a>(texts: &'a [Placed], text: &str) -> &'a Placed {
    let found = texts.iter().find(|placed| placed.text == text);
    found.unwrap_or_else(|| panic!("no text {text}: {}", all_text(texts)))
}

/// A click on the text, as the events of one frame for the press and one for the
/// release.
fn click(ctx: &egui::Context, size: egui::Vec2, window: &mut RinexWindow, text: &str) {
    let (texts, _) = draw(ctx, size, window);
    let pos = find(&texts, text).rect.center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let moved = egui::Event::PointerMoved(pos);
    frame(ctx, size, window, vec![moved, button(true)]);
    frame(ctx, size, window, vec![button(false)]);
}

/// A made-up result with a row for each file.
fn made() -> Made {
    let rows = default_names("ubx_20260101_120000.ubx", 211)
        .into_iter()
        .zip(RINEX_FILES)
        .enumerate()
        .map(|(index, (name, file))| Row {
            name: name.expect("version 2.11 has all files"),
            file,
            count: match index {
                0 => Count::Records(22_350),
                1 => Count::Records(214),
                2 => Count::OldStays,
                _ => Count::NoData,
            },
        })
        .collect();
    let time = |second| Time::from_gps_week(2399, second).expect("a time");
    Made {
        rows,
        time_marks: 3,
        span: Some((time(388_801.0), time(411_150.0))),
        left: Vec::new(),
    }
}

/// A recording that does not exist, with a name of `length` characters.
fn recording(length: usize) -> String {
    format!("{}.ubx", "r".repeat(length))
}

/// A window whose work waits for the test.
struct Held {
    window: RinexWindow,
    started: Arc<AtomicUsize>,
    end: Sender<Result<Made, Failure>>,
}

fn held() -> Held {
    let started = Arc::new(AtomicUsize::new(0));
    let (end, ended) = channel();
    let ended = Mutex::new(ended);
    let count = Arc::clone(&started);
    let mut window = RinexWindow::default();
    window.work = Arc::new(move |_, progress| {
        progress.set_total(100);
        progress.add_done(58);
        // Counted last: a test that sees the count sees the progress too.
        count.fetch_add(1, Ordering::SeqCst);
        ended
            .lock()
            .expect("lock")
            .recv()
            .expect("the test ends it")
    });
    Held {
        window,
        started,
        end,
    }
}

/// Waits until the made-up work has set its progress `jobs` times.
fn wait_for_jobs(started: &AtomicUsize, jobs: usize) {
    let end = Instant::now() + Duration::from_secs(60);
    while started.load(Ordering::SeqCst) < jobs {
        assert!(Instant::now() < end, "the work did not start");
        std::thread::yield_now();
    }
}

/// Draws until the thread has given its result.
fn finish(ctx: &egui::Context, held: &mut Held, result: Result<Made, Failure>) {
    held.end.send(result).expect("the work waits");
    while held.window.busy().is_some() {
        frame(ctx, SCREENS[0], &mut held.window, Vec::new());
        std::thread::yield_now();
    }
}

/// Every button is inside the window of the program and can be seen whole.
fn assert_buttons(
    (texts, rect): &(Vec<Placed>, Option<egui::Rect>),
    size: egui::Vec2,
    buttons: &[&str],
) {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let rect = rect.expect("the window is open");
    assert!(screen.contains_rect(rect), "{size:?}: {rect:?}");
    for button in buttons {
        let placed = find(texts, button);
        assert!(screen.contains_rect(placed.rect), "{size:?} {button}");
        assert!(placed.clip.contains_rect(placed.rect), "{size:?} {button}");
    }
}

/// Each state in both themes and both sizes, with the nine names of version 2.11
/// and a name of 120 letters.
#[test]
fn every_button_is_inside_the_window() {
    let message = text::NO_MEASUREMENTS.to_owned();
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for size in SCREENS {
            for length in [8, 120] {
                let ctx = egui::Context::default();
                ctx.set_theme(theme);
                let mut held = held();
                held.window.choices.version = Version::V211;
                held.window.open(Path::new(&recording(length)));
                let drawn = draw(&ctx, size, &mut held.window);
                assert_buttons(&drawn, size, &[text::MAKE, text::CLOSE]);
                let shown = all_text(&drawn.0);
                assert!(shown.contains(text::FILES_HEADING) && shown.contains(".obs"));

                click(&ctx, size, &mut held.window, text::MAKE);
                let drawn = draw(&ctx, size, &mut held.window);
                assert_buttons(&drawn, size, &[text::CANCEL]);
                assert!(!all_text(&drawn.0).contains(text::CLOSE));

                finish(&ctx, &mut held, Ok(made()));
                let drawn = draw(&ctx, size, &mut held.window);
                assert_buttons(&drawn, size, &[text::CLOSE]);
                let shown = all_text(&drawn.0);
                for part in [
                    "22,350",
                    text::EPOCHS,
                    text::OLD_STAYS,
                    text::NOT_MADE,
                    "Time marks: 3",
                    "2026-01-01, 12:00:01 to 18:12:30 GPST",
                ] {
                    assert!(shown.contains(part), "{part}: {shown}");
                }

                held.window.state = Some(failed(
                    "x.ubx".to_owned(),
                    Failure::Message(message.clone()),
                ));
                let drawn = draw(&ctx, size, &mut held.window);
                assert_buttons(&drawn, size, &[text::TRY_AGAIN, text::CLOSE]);
            }
        }
    }
}

/// A click on the button that replaces a file starts one job; while it runs no
/// other recording is taken. Then the other ways out: cancel, failure, close.
#[test]
fn one_job_and_the_ways_out() {
    let folder = std::env::temp_dir().join(format!("rtklib2-gui-window-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("log.obs"), "old").expect("file");
    let ctx = egui::Context::default();
    let size = SCREENS[1];
    let mut held = held();
    held.window.open(&folder.join("log.ubx"));
    let replace = "Replace 1 file and make RINEX";
    assert!(all_text(&draw(&ctx, size, &mut held.window).0).contains(text::REPLACED));

    click(&ctx, size, &mut held.window, replace);
    assert_eq!(held.window.busy(), Some("RINEX files are being made."));
    held.window.open(Path::new("other.ubx"));
    wait_for_jobs(&held.started, 1);
    let shown = all_text(&draw(&ctx, size, &mut held.window).0);
    assert!(shown.contains("log.ubx") && !shown.contains("other.ubx"));
    assert!(shown.contains("58%"), "{shown}");

    click(&ctx, size, &mut held.window, text::CANCEL);
    finish(&ctx, &mut held, Err(Failure::Cancelled));
    assert_eq!(held.started.load(Ordering::SeqCst), 1);
    let shown = all_text(&draw(&ctx, size, &mut held.window).0);
    assert!(
        shown.contains(text::CANCELLED) && shown.contains(replace),
        "{shown}"
    );

    click(&ctx, size, &mut held.window, replace);
    finish(
        &ctx,
        &mut held,
        Err(Failure::Message("made-up failure".to_owned())),
    );
    assert!(all_text(&draw(&ctx, size, &mut held.window).0).contains("made-up failure"));
    click(&ctx, size, &mut held.window, text::TRY_AGAIN);
    click(&ctx, size, &mut held.window, text::CLOSE);
    assert!(draw(&ctx, size, &mut held.window).1.is_none());
    assert_eq!(held.started.load(Ordering::SeqCst), 2);
    std::fs::remove_dir_all(&folder).expect("remove");
}

/// The version changes the names; the other choices stay while the program runs.
#[test]
fn the_choices_are_kept() {
    let ctx = egui::Context::default();
    let size = SCREENS[0];
    let mut window = RinexWindow::default();
    window.open(Path::new("log.ubx"));
    click(&ctx, size, &mut window, text::DOPPLER);
    assert!(!all_text(&draw(&ctx, size, &mut window).0).contains(".gnav"));
    click(&ctx, size, &mut window, text::VERSION_211);
    assert!(all_text(&draw(&ctx, size, &mut window).0).contains(".gnav"));
    click(&ctx, size, &mut window, text::CLOSE);
    window.open(Path::new("next.ubx"));
    let Some(State::Choose { plan, .. }) = &window.state else {
        panic!("no choice");
    };
    let expected = Choices {
        version: Version::V211,
        strength: true,
        doppler: false,
    };
    assert_eq!(plan.choices(), expected);
}

/// The end of the program drops the window: the work is told to stop, and the drop
/// waits for its end.
#[test]
fn a_dropped_window_stops_the_work_and_waits() {
    let ctx = egui::Context::default();
    let (seen, saw) = channel();
    let mut window = RinexWindow::default();
    window.work = Arc::new(move |_, progress| {
        while !progress.is_cancelled() {
            std::thread::yield_now();
        }
        seen.send(()).expect("the test waits");
        Err(Failure::Cancelled)
    });
    window.open(Path::new("log.ubx"));
    click(&ctx, SCREENS[0], &mut window, text::MAKE);
    assert!(window.busy().is_some());
    drop(window);
    assert_eq!(saw.try_recv(), Ok(()), "the drop did not wait for the end");
}

/// The one text of the frame that has [`CUT`] in it and ends with `ending`.
fn cut_name<'a>(texts: &'a [Placed], ending: &str) -> &'a Placed {
    let found = texts
        .iter()
        .find(|placed| placed.text.contains(CUT) && placed.text.ends_with(ending));
    found.unwrap_or_else(|| panic!("no cut name {ending}: {}", all_text(texts)))
}

/// Long names are cut in the middle, so the endings tell them apart in each state.
#[test]
fn long_names_keep_their_endings() {
    let stem = "r".repeat(120);
    for size in SCREENS {
        let ctx = egui::Context::default();
        let mut held = held();
        held.window.open(Path::new(&format!("{stem}.ubx")));
        let drawn = draw(&ctx, size, &mut held.window);
        for ending in [".ubx", ".obs", ".nav", ".sbs"] {
            let placed = cut_name(&drawn.0, ending);
            assert!(placed.text.starts_with("rrr"), "{}", placed.text);
            assert!(placed.clip.contains_rect(placed.rect), "{ending}");
        }
        click(&ctx, size, &mut held.window, text::MAKE);
        cut_name(&draw(&ctx, size, &mut held.window).0, ".ubx");
        let mut result = made();
        for row in &mut result.rows {
            row.name = row.name.replace("ubx_20260101_120000", &stem);
        }
        finish(&ctx, &mut held, Ok(result));
        let drawn = draw(&ctx, size, &mut held.window);
        for ending in [".ubx", ".obs", ".nav", ".gnav"] {
            cut_name(&drawn.0, ending);
        }
    }
}

/// The pointer on a cut name shows the whole name.
#[test]
fn a_cut_name_shows_whole_on_hover() {
    let name = format!("{}.ubx", "r".repeat(120));
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let size = SCREENS[1];
    let mut window = RinexWindow::default();
    window.open(Path::new(&name));
    let (texts, _) = draw(&ctx, size, &mut window);
    assert!(!all_text(&texts).contains(&name));
    let pos = cut_name(&texts, ".ubx").rect.center();
    frame(
        &ctx,
        size,
        &mut window,
        vec![egui::Event::PointerMoved(pos)],
    );
    let (texts, _) = draw(&ctx, size, &mut window);
    assert!(all_text(&texts).contains(&name), "{}", all_text(&texts));
}

/// A recording of another day names both days.
#[test]
fn a_span_over_two_days_names_both() {
    let time = |second| Time::from_gps_week(2399, second).expect("a time");
    assert_eq!(
        text::span(time(431_999.0), time(432_001.0)),
        "2026-01-01, 23:59:59 to 2026-01-02, 00:00:01 GPST"
    );
}
