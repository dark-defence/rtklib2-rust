//! Drawing tests of the window of RINEX files: no window of the system, no receiver.
//! The recordings and the results are made up.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};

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
