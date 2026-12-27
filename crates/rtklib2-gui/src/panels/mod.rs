//! The panels of the main window, and the small text and colour helpers that they
//! share.

use eframe::egui;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_formats::ubx::ids;
use rtklib2_formats::ubx::nav_sat::{Health, SignalQuality};

use crate::layers::{Mark, paint_mark};
use crate::track::SolutionKind;

pub(crate) mod config;
pub(crate) mod connection;
pub(crate) mod corrections;
pub(crate) mod dashboard;
pub(crate) mod device;
pub(crate) mod fix;
pub(crate) mod known_point;
pub(crate) mod left;
pub(crate) mod map;
pub(crate) mod messages;
pub(crate) mod plots;
pub(crate) mod receivers;
pub(crate) mod rinex;
pub(crate) mod rtklib2;

pub(crate) mod satellites;

pub(crate) mod signals;
pub(crate) mod sky;
pub(crate) mod start;
pub(crate) mod status_bar;
pub(crate) mod time_bar;

/// A plot that the user cannot move: zoom, drag, scroll and boxed zoom are off. The
/// plots of live values start from it.
pub(crate) fn fixed_plot<'a>(id: impl egui::AsIdSalt) -> egui_plot::Plot<'a> {
    egui_plot::Plot::new(id)
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
}

/// Draws a word and the box that belongs to it in a row that wraps, both in the
/// same row: a new row starts before the word when the two do not fit beside what
/// stands there. `add` draws them and gives the two responses; `salt` is unique in
/// `ui`.
pub(crate) fn keep_together<const N: usize>(
    ui: &mut egui::Ui,
    salt: &str,
    add: impl FnOnce(&mut egui::Ui) -> [egui::Response; N],
) {
    kept(ui, salt, false, add);
}

/// The width of a separator, points: the default of `egui::Separator`.
const SEPARATOR_WIDTH: f32 = 6.0;

/// The radius of the mark of a state line, points.
const STATE_RADIUS: f32 = 6.0;

/// [`keep_together`] for a group that a separator sets off from the one before it.
/// The separator is drawn only when the group stays in that line.
pub(crate) fn keep_group<const N: usize>(
    ui: &mut egui::Ui,
    salt: &str,
    add: impl FnOnce(&mut egui::Ui) -> [egui::Response; N],
) {
    kept(ui, salt, true, add);
}

fn kept<const N: usize>(
    ui: &mut egui::Ui,
    salt: &str,
    separated: bool,
    add: impl FnOnce(&mut egui::Ui) -> [egui::Response; N],
) {
    // The width of the parts is known from the frame before.
    let id = ui.make_persistent_id(salt);
    let known: Option<f32> = ui.data(|data| data.get_temp(id));
    let at_start = ui.cursor().left() <= ui.max_rect().left() + 1.0;
    let line = if separated {
        SEPARATOR_WIDTH + ui.spacing().item_spacing.x
    } else {
        0.0
    };
    let room = ui.available_size_before_wrap().x;
    if !at_start && known.is_some_and(|width| line + width > room) {
        ui.end_row();
        // The word stands in the middle of a row as high as the box.
        ui.set_row_height(ui.spacing().interact_size.y);
    } else if separated && !at_start {
        ui.separator();
    }
    let parts = add(ui);
    let gaps = ui.spacing().item_spacing.x * (N - 1) as f32;
    let width = parts.iter().map(|part| part.rect.width()).sum::<f32>() + gaps;
    if known != Some(width) {
        ui.data_mut(|data| data.insert_temp(id, width));
        ui.ctx().request_repaint();
        // Parts that were drawn apart are laid out once more, before they are shown.
        let row = parts[0].rect.y_range();
        if parts
            .iter()
            .any(|part| !row.intersects(part.rect.y_range()))
        {
            ui.ctx().request_discard("a word apart from its box");
        }
    }
}

/// Colour of a value that is older than the stale limit.
pub(crate) const STALE_COLOR: egui::Color32 = egui::Color32::GRAY;

/// One row of the table of [`distance_text`]: a distance shows in `unit_m` metres
/// with `decimals` decimals, while the rounded value stays below `below_m` metres.
struct DistanceRow {
    unit_m: f64,
    decimals: usize,
    unit: &'static str,
    below_m: f64,
}

/// The rows of [`distance_text`], from the smallest distances up (start values,
/// `untested`).
const DISTANCE_ROWS: [DistanceRow; 5] = [
    DistanceRow {
        unit_m: 0.001,
        decimals: 0,
        unit: "mm",
        below_m: 0.1,
    },
    DistanceRow {
        unit_m: 1.0,
        decimals: 2,
        unit: "m",
        below_m: 10.0,
    },
    DistanceRow {
        unit_m: 1.0,
        decimals: 1,
        unit: "m",
        below_m: 1000.0,
    },
    DistanceRow {
        unit_m: 1000.0,
        decimals: 1,
        unit: "km",
        below_m: 100_000.0,
    },
    DistanceRow {
        unit_m: 1000.0,
        decimals: 0,
        unit: "km",
        below_m: f64::INFINITY,
    },
];

/// `value` with `decimals` decimals; a value that rounds to zero has no sign.
pub(crate) fn number_text(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => text,
    }
}

/// A place: latitude and longitude in degrees with `decimals` decimals.
pub(crate) fn place_text(lat_deg: f64, lon_deg: f64, decimals: usize) -> String {
    format!("lat {lat_deg:.decimals$} deg, lon {lon_deg:.decimals$} deg")
}

/// The text of a distance of `m` metres, for example `8 mm`, `1.31 m` or `12.3 km`. A
/// value that rounds up to the limit of its row shows in the next row.
pub(crate) fn distance_text(m: f64) -> String {
    for row in &DISTANCE_ROWS {
        let scale = 10f64.powi(row.decimals as i32);
        let shown = (m / row.unit_m * scale).round() / scale;
        if shown * row.unit_m < row.below_m {
            return format!("{shown:.*} {}", row.decimals, row.unit);
        }
    }
    // Only a value that is not finite reaches this line.
    format!("{m} m")
}

/// What follows a text that [`shown_text`] has cut.
const CUT_MARK: &str = "...";

/// True for a character that the program shows as its escape: a control character, a
/// mark of the writing direction, U+200B to U+200F, U+FEFF, and the separators U+2028
/// and U+2029. Other characters that are not seen, for example U+2060, stay as they
/// are.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}

/// A text of a caster or a station as the program shows it: each hidden character is
/// written as its escape, for example `\u{202e}`, and the text is cut after at most
/// `most` characters, with `...` behind it. An escape is never cut.
pub(crate) fn shown_text(text: &str, most: usize) -> String {
    let mut shown = String::new();
    let mut length = 0;
    for c in text.chars() {
        let part = if is_hidden(c) {
            c.escape_unicode().to_string()
        } else {
            c.to_string()
        };
        length += part.chars().count();
        if length > most {
            shown.push_str(CUT_MARK);
            break;
        }
        shown.push_str(&part);
    }
    shown
}

/// The label of a satellite: the id of the library (`G05`), or the raw `gnssId` and
/// `svId` when the library has no satellite for them.
pub(crate) fn satellite_label(satellite: Option<Satellite>, gnss_id: u8, sv_id: u8) -> String {
    match satellite {
        Some(satellite) => satellite.to_string(),
        None => format!("?{gnss_id}/{sv_id}"),
    }
}

/// The system of a satellite: the one of the library satellite, or else the one that
/// `gnssId` names (UBX-22008968 R01, 1.5.2). A satellite that the library drops (for
/// example BeiDou above 50 or GLONASS 255) has no library satellite but still has its
/// system.
pub(crate) fn system_of(satellite: Option<Satellite>, gnss_id: u8) -> Option<System> {
    satellite
        .map(|s| s.system())
        .or_else(|| ids::system(gnss_id))
}

/// "yes" or "no".
pub(crate) fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}

/// The text of a value that the document does not list.
pub(crate) fn not_listed_text(raw: u8) -> String {
    format!("not listed ({raw})")
}

/// The name of a system for the legend; `None` is a satellite that has no system.
pub(crate) fn system_name(system: Option<System>) -> &'static str {
    match system {
        Some(System::Gps) => "GPS",
        Some(System::Glonass) => "GLONASS",
        Some(System::Galileo) => "Galileo",
        Some(System::Qzss) => "QZSS",
        Some(System::BeiDou) => "BeiDou",
        Some(System::Navic) => "NavIC",
        Some(System::Sbas) => "SBAS",
        // `System` is `non_exhaustive`, so `Some(_)` needs an arm of its own.
        None | Some(_) => "other",
    }
}

/// A line that says a state: a mark of its shape in the colour of `kind`, and the
/// words, so that the colour never stands alone.
pub(crate) fn marked_state(ui: &mut egui::Ui, mark: Mark, kind: SolutionKind, words: &str) {
    ui.horizontal(|ui| {
        let side = egui::Vec2::splat(2.0 * STATE_RADIUS + 2.0);
        let (rect, response) = ui.allocate_exact_size(side, egui::Sense::hover());
        let color = kind_color(kind, ui.visuals().dark_mode);
        paint_mark(ui.painter(), rect.center(), STATE_RADIUS, mark, color);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, words));
        ui.add(egui::Label::new(words).wrap());
    });
}

/// The colour of a kind of solution, for the dark and the light theme.
pub(crate) fn kind_color(kind: SolutionKind, dark: bool) -> egui::Color32 {
    let (dark_color, light_color) = match kind {
        SolutionKind::Fix => ((0x00, 0xa8, 0x88), (0x00, 0x8f, 0x78)),
        SolutionKind::Float => ((0xfb, 0xb3, 0x15), (0xf2, 0xa6, 0x00)),
        SolutionKind::Corrected => ((0x33, 0x8c, 0xed), (0x25, 0x7d, 0xe0)),
        SolutionKind::Single => ((0xdc, 0x3c, 0x3d), (0xc4, 0x26, 0x2e)),
        SolutionKind::Other => ((0x80, 0x80, 0x80), (0x80, 0x80, 0x80)),
    };
    let (r, g, b) = if dark { dark_color } else { light_color };
    egui::Color32::from_rgb(r, g, b)
}

/// The colour of a system (start values, `untested`).
pub(crate) fn system_color(system: Option<System>) -> egui::Color32 {
    match system {
        Some(System::Gps) => egui::Color32::from_rgb(66, 133, 244),
        Some(System::Glonass) => egui::Color32::from_rgb(219, 68, 55),
        Some(System::Galileo) => egui::Color32::from_rgb(15, 157, 88),
        Some(System::Qzss) => egui::Color32::from_rgb(171, 71, 188),
        Some(System::BeiDou) => egui::Color32::from_rgb(244, 160, 0),
        Some(System::Navic) => egui::Color32::from_rgb(0, 172, 193),
        Some(System::Sbas) => egui::Color32::from_rgb(120, 144, 156),
        // `System` is `non_exhaustive`, so `Some(_)` needs an arm of its own.
        None | Some(_) => egui::Color32::from_rgb(158, 158, 158),
    }
}

/// The text of a signal quality indicator (UBX-22008968 R01, 3.15.16, `qualityInd`).
pub(crate) fn quality_text(quality: SignalQuality) -> String {
    match quality {
        SignalQuality::NoSignal => "no signal".to_owned(),
        SignalQuality::Searching => "searching".to_owned(),
        SignalQuality::Acquired => "acquired".to_owned(),
        SignalQuality::Unusable => "unusable".to_owned(),
        SignalQuality::CodeLocked => "code locked".to_owned(),
        SignalQuality::CodeAndCarrierLocked => "code and carrier locked".to_owned(),
        SignalQuality::Other(raw) => not_listed_text(raw),
    }
}

/// The text of a health flag (3.15.16, `health`).
pub(crate) fn health_text(health: Health) -> String {
    match health {
        Health::Unknown => "unknown".to_owned(),
        Health::Healthy => "healthy".to_owned(),
        Health::Unhealthy => "unhealthy".to_owned(),
        Health::Other(raw) => not_listed_text(raw),
    }
}

/// What a view says when it has no `what`. A recording is seen at the shown time, and
/// the text speaks of the data up to it.
pub(crate) fn none_text(what: &str, recording: bool) -> String {
    if recording {
        format!("No {what} in this recording up to this time")
    } else {
        format!("No {what} yet")
    }
}

/// A text label, grey when the value is stale.
pub(crate) fn value_label(
    ui: &mut egui::Ui,
    text: impl Into<String>,
    stale: bool,
) -> egui::Response {
    let text = egui::RichText::new(text);
    ui.label(if stale { text.color(STALE_COLOR) } else { text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn satellite_label_uses_the_library_id_or_the_raw_ids() {
        // `G05`: the satellite id of GPS PRN 5, as RTKLIB-EX writes it.
        let gps5 = Satellite::new(System::Gps, 5).unwrap();
        assert_eq!(satellite_label(Some(gps5), 0, 5), "G05");
        assert_eq!(satellite_label(None, 4, 9), "?4/9");
    }

    // Texts of the six listed qualities and of an unlisted value (3.15.16).
    #[test]
    fn quality_and_health_texts() {
        assert_eq!(quality_text(SignalQuality::NoSignal), "no signal");
        assert_eq!(quality_text(SignalQuality::Searching), "searching");
        assert_eq!(quality_text(SignalQuality::Acquired), "acquired");
        assert_eq!(quality_text(SignalQuality::Unusable), "unusable");
        assert_eq!(quality_text(SignalQuality::CodeLocked), "code locked");
        assert_eq!(
            quality_text(SignalQuality::CodeAndCarrierLocked),
            "code and carrier locked"
        );
        assert_eq!(quality_text(SignalQuality::Other(9)), "not listed (9)");
        assert_eq!(health_text(Health::Unknown), "unknown");
        assert_eq!(health_text(Health::Healthy), "healthy");
        assert_eq!(health_text(Health::Unhealthy), "unhealthy");
        assert_eq!(health_text(Health::Other(3)), "not listed (3)");
    }

    // A satellite that the library drops keeps the system of its `gnssId` (1.5.2:
    // gnssId 3 is BeiDou, 6 is GLONASS). BeiDou svId 60 and GLONASS svId 255 (1.5.3)
    // have no library satellite.
    #[test]
    fn a_dropped_satellite_keeps_its_system() {
        assert_eq!(ids::satellite(3, 60), None);
        assert_eq!(ids::satellite(6, 255), None);
        assert_eq!(system_of(None, 3), Some(System::BeiDou));
        assert_eq!(system_of(None, 6), Some(System::Glonass));
        assert_eq!(system_of(None, 4), None, "IMES has no system");
        let gps5 = Satellite::new(System::Gps, 5).unwrap();
        assert_eq!(system_of(Some(gps5), 0), Some(System::Gps));
    }

    #[test]
    fn a_value_that_rounds_to_zero_has_no_sign() {
        for (value, decimals, text) in [
            (-0.0, 3, "0.000"),
            (-1e-12, 3, "0.000"),
            (-0.000_4, 3, "0.000"),
            (-0.000_6, 3, "-0.001"),
            (-0.4, 0, "0"),
            (12.5, 1, "12.5"),
        ] {
            assert_eq!(number_text(value, decimals), text, "{value}");
        }
    }

    // The values of each row, and the three values that round up to the next row.
    #[test]
    fn distance_texts() {
        for (m, text) in [
            (0.0, "0 mm"),
            (0.008, "8 mm"),
            (0.0996, "0.10 m"),
            (1.314, "1.31 m"),
            (9.996, "10.0 m"),
            (131.46, "131.5 m"),
            (999.96, "1.0 km"),
            (12_340.0, "12.3 km"),
            (99_960.0, "100 km"),
            (1_234_000.0, "1234 km"),
        ] {
            assert_eq!(distance_text(m), text, "{m}");
        }
    }

    // Both ends of each range of hidden characters, and the neighbours of the ends.
    // The ranges are written here by hand from the Unicode code charts.
    #[test]
    fn hidden_characters_are_shown_as_escapes() {
        for c in [
            '\u{0}', '\t', '\n', '\u{1f}', '\u{7f}', '\u{9f}', '\u{061c}', '\u{200b}', '\u{200f}',
            '\u{2028}', '\u{202e}', '\u{2066}', '\u{2069}', '\u{feff}',
        ] {
            let expected = format!("a\\u{{{:x}}}b", u32::from(c));
            assert_eq!(shown_text(&format!("a{c}b"), 64), expected, "{c:?}");
        }
        for c in [
            ' ', '~', '\u{a0}', '\u{061b}', '\u{061d}', '\u{200a}', '\u{2010}', '\u{2027}',
            '\u{202f}', '\u{2065}', '\u{206a}', '\u{fefe}', '\u{ff00}', '\u{e9}',
        ] {
            assert_eq!(shown_text(&c.to_string(), 64), c.to_string(), "{c:?}");
        }
        assert_eq!(shown_text("\u{202e}", 64), r"\u{202e}");
    }

    // `\u{202e}` has 8 characters.
    #[test]
    fn a_long_text_is_cut_and_an_escape_stays_whole() {
        assert_eq!(shown_text("abcd", 4), "abcd");
        assert_eq!(shown_text("abcde", 4), "abcd...");
        assert_eq!(shown_text("\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}...");
        assert_eq!(shown_text("ab\u{202e}c", 10), r"ab\u{202e}...");
        assert_eq!(shown_text("ab\u{202e}c", 9), "ab...");
        assert_eq!(shown_text("", 0), "");
    }

    // A connection can still send it; a recording cannot.
    #[test]
    fn the_words_for_a_missing_thing() {
        assert_eq!(none_text("NAV-SAT", false), "No NAV-SAT yet");
        assert_eq!(
            none_text("NAV-SAT", true),
            "No NAV-SAT in this recording up to this time"
        );
    }

    #[test]
    fn yes_no_texts() {
        assert_eq!(yes_no(true), "yes");
        assert_eq!(yes_no(false), "no");
    }

    #[test]
    fn every_system_has_its_own_name_and_colour() {
        let systems = [
            System::Gps,
            System::Glonass,
            System::Galileo,
            System::Qzss,
            System::BeiDou,
            System::Navic,
            System::Sbas,
        ];
        for (i, a) in systems.iter().enumerate() {
            for b in &systems[i + 1..] {
                assert_ne!(system_name(Some(*a)), system_name(Some(*b)));
                assert_ne!(system_color(Some(*a)), system_color(Some(*b)));
            }
            assert_ne!(system_color(Some(*a)), system_color(None));
        }
        assert_eq!(system_name(None), "other");
    }
}
