//! The icon of the program: the black and white mark of `guide/images/logo.svg`.
//!
//! The picture files in `assets/` are made from that file with `rsvg-convert`.
//! Run these commands in the root of the repository:
//!
//! ```sh
//! A=crates/rtklib2-gui/assets
//! for s in 16 32 48 256; do
//!     rsvg-convert -w $s -h $s -o $A/icon_$s.png guide/images/logo.svg
//! done
//! rsvg-convert -w 432 -h 432 --page-width 512 --page-height 512 --left 40 --top 40 \
//!     -o $A/icon_macos.png guide/images/logo.svg
//! ```
//!
//! The picture for macOS has a clear edge around the mark, as the icons of the
//! Dock have. Without it the mark is larger than its neighbours there.

use eframe::egui;

/// The mark with a clear edge, 512 pixels, for macOS.
const MACOS: &[u8] = include_bytes!("../assets/icon_macos.png");

/// The mark, 256 pixels, for the other systems.
const OTHER: &[u8] = include_bytes!("../assets/icon_256.png");

/// The picture that the window hands to the system.
pub fn window_icon() -> egui::IconData {
    let png = if cfg!(target_os = "macos") {
        MACOS
    } else {
        OTHER
    };
    eframe::icon_data::from_png_bytes(png).expect("the icon in the program is a PNG picture")
}

#[cfg(test)]
mod tests {
    use super::{MACOS, OTHER};
    use eframe::egui;

    /// Side of the drawing in `logo.svg`, in its units.
    const DRAWING: f64 = 256.0;

    /// White parts of the mark, in units of the drawing: the receiver, the body of
    /// the satellite, its two panels and the three arcs.
    const WHITE: [(f64, f64); 7] = [
        (64.0, 192.0),
        (174.0, 82.0),
        (137.2, 45.2),
        (210.8, 118.8),
        (134.4, 121.6),
        (116.0, 140.0),
        (97.6, 158.4),
    ];

    /// Black parts of the plate: two places near its edges and three between the arcs.
    const BLACK: [(f64, f64); 5] = [
        (40.0, 40.0),
        (128.0, 240.0),
        (125.2, 130.8),
        (106.8, 149.2),
        (80.7, 175.3),
    ];

    /// Places outside the round corners of the plate.
    const CLEAR: [(f64, f64); 4] = [(2.0, 2.0), (253.0, 2.0), (2.0, 253.0), (253.0, 253.0)];

    /// The colour of the pixel at a place of the drawing, when the drawing fills
    /// `span` pixels of the picture from `edge` on.
    fn colour(icon: &egui::IconData, at: (f64, f64), edge: f64, span: f64) -> [u8; 4] {
        let [x, y] = [at.0, at.1].map(|unit| (edge + unit * span / DRAWING).floor() as usize);
        let start = (y * icon.width as usize + x) * 4;
        icon.rgba[start..start + 4]
            .try_into()
            .expect("four bytes of one pixel")
    }

    #[test]
    fn the_window_pictures_show_the_mark() {
        for (png, side, edge, span) in [(OTHER, 256, 0.0, 256.0), (MACOS, 512, 40.0, 432.0)] {
            let icon = eframe::icon_data::from_png_bytes(png).expect("a PNG picture");
            assert_eq!([icon.width, icon.height], [side, side]);
            for at in WHITE {
                assert_eq!(colour(&icon, at, edge, span), [255; 4], "{side}: {at:?}");
            }
            for at in BLACK {
                let found = colour(&icon, at, edge, span);
                assert_eq!(found, [0, 0, 0, 255], "{side}: {at:?}");
            }
            for at in CLEAR {
                assert_eq!(colour(&icon, at, edge, span)[3], 0, "{side}: {at:?}");
            }
        }
    }

    #[test]
    fn the_picture_for_macos_has_a_clear_edge() {
        let icon = eframe::icon_data::from_png_bytes(MACOS).expect("a PNG picture");
        let middle = icon.height / 2;
        for x in (0..=48).chain(463..=511) {
            let start = ((middle * icon.width + x) * 4) as usize;
            assert_eq!(icon.rgba[start + 3], 0, "column {x}");
        }
    }

    #[test]
    fn the_places_of_the_pictures_are_those_of_the_drawing() {
        let drawing = include_str!("../../../guide/images/logo.svg");
        for part in [
            r#"x="6" y="6" width="244" height="244" rx="54""#,
            "translate(174 82) rotate(45)",
            r#"cx="64" cy="192" r="19""#,
            "A56 56 0 0 1 121.1 100.2",
            "A82 82 0 0 1 94.8 103.2",
            "A108 108 0 0 1 68.4 104.5",
        ] {
            assert!(
                drawing.contains(part),
                "the mark changed: make the icon files again with the commands in the \
                 documentation of this module"
            );
        }
    }
}
