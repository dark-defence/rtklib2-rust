//! What the comparison draws on the ground: the ellipses of the estimates around the
//! large marks, and the lines from the reference to the other tracks.

use eframe::egui;
use rtklib2_core::coord::{EnuVector, enu_to_ecef};

use super::{Compare, Lines, Table};
use crate::estimate::{Axes, Estimate};
use crate::map::moves::seen_at;
use crate::map::projection::{Projection, on_ground};

/// The points of an ellipse on the ground.
const ELLIPSE_POINTS: usize = 64;

/// An ellipse whose long half axis is smaller or larger than this on the screen is not
/// drawn: the mark covers a small one (points, start values, `untested`).
const AXIS_LEAST: f64 = 8.0;
const AXIS_MOST: f64 = 100_000.0;

/// The width of a line between two tracks, over its rim, and of the edge of an ellipse
/// (points, start values, `untested`).
pub(crate) const LINE_WIDTH: f32 = 2.4;
const EDGE_WIDTH: f32 = 1.5;

/// The part of the colour that the inside of an ellipse has (start value, `untested`).
const FILL_PART: f32 = 0.15;

/// The dash and the gap of the circle of a reported radius (points).
const DASH: f32 = 5.0;

/// The estimate of a large mark, with the ground point and the colour of the mark.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Around {
    pub(crate) middle: [f64; 3],
    pub(crate) estimate: Estimate,
    pub(crate) color: egui::Color32,
}

/// How the lines are drawn: the colour of the line and that of its rim.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LineInk {
    pub(crate) color: egui::Color32,
    pub(crate) rim: egui::Color32,
    pub(crate) rim_width: f32,
}

/// The points of the ellipse `axes` around the ground point `middle` (ECEF, m).
fn ellipse(middle: [f64; 3], axes: Axes) -> Vec<[f64; 3]> {
    let place = on_ground(middle);
    let (sin, cos) = axes.angle_rad.sin_cos();
    let points = (0..ELLIPSE_POINTS).map(|i| {
        let turn = std::f64::consts::TAU * i as f64 / ELLIPSE_POINTS as f64;
        let (along, across) = (axes.major_m * turn.cos(), axes.minor_m * turn.sin());
        let east = along * cos - across * sin;
        let north = along * sin + across * cos;
        let offset = enu_to_ecef(&place, &EnuVector::from_raw([east, north, 0.0])).into_array();
        std::array::from_fn(|axis| middle[axis] + offset[axis])
    });
    points.collect()
}

/// The ellipse of one large mark, when its size on the screen allows it: filled, with
/// an edge, and dashed for a radius that a receiver reports.
fn shapes_of(projection: &Projection, one: Around, out: &mut Vec<egui::Shape>) {
    let (axes, reported) = match (one.estimate, one.estimate.axes()) {
        (_, Some(axes)) => (axes, false),
        (Estimate::Reported(radius), None) => {
            let radius = f64::from(radius);
            let circle = Axes {
                major_m: radius,
                minor_m: radius,
                angle_rad: 0.0,
            };
            (circle, true)
        }
        (_, None) => return,
    };
    let size = axes.major_m / projection.metres_per_point_at(one.middle);
    if !(AXIS_LEAST..=AXIS_MOST).contains(&size) {
        return;
    }
    let points = ellipse(one.middle, axes).into_iter();
    let Some(mut points) = points
        .map(|point| seen_at(projection, point))
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let fill = one.color.gamma_multiply(FILL_PART);
    let edge = egui::Stroke::new(EDGE_WIDTH, one.color);
    let outline = if reported { egui::Stroke::NONE } else { edge };
    out.push(egui::Shape::convex_polygon(points.clone(), fill, outline));
    if reported {
        points.extend(points.first().copied());
        out.extend(egui::Shape::dashed_line(&points, edge, DASH, DASH));
    }
}

/// The ellipses, the lines `every` of the moments of every N seconds above them, and
/// the lines of the card `table` above those.
pub(crate) fn under(
    projection: &Projection,
    compare: &Compare,
    table: Option<&Table>,
    around: &[Around],
    every: Vec<egui::Shape>,
    ink: LineInk,
) -> Vec<egui::Shape> {
    let mut out = Vec::new();
    if compare.ellipses {
        for &one in around {
            shapes_of(projection, one, &mut out);
        }
    }
    out.extend(every);
    let rows = table.filter(|_| compare.lines != Lines::Off);
    let rows = rows.map(|table| &table.rows);
    let ends = rows.into_iter().flatten().filter_map(|row| row.ends);
    let lines: Vec<[egui::Pos2; 2]> = ends
        .filter_map(|[from, to]| Some([seen_at(projection, from)?, seen_at(projection, to)?]))
        .collect();
    let rim = egui::Stroke::new(LINE_WIDTH + 2.0 * ink.rim_width, ink.rim);
    let over = egui::Stroke::new(LINE_WIDTH, ink.color);
    for stroke in [rim, over] {
        out.extend(
            lines
                .iter()
                .map(|&ends| egui::Shape::line_segment(ends, stroke)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    //! Each assert message starts with the id of its check; search the id in this file
    //! to find the check.
    use super::*;
    use crate::map::projection::Camera;
    use rtklib2_core::coord::{Geodetic, ecef_to_enu, geodetic_to_ecef};

    // A half axis of 7.9 points on the screen is under the mark, one of 8.1 is drawn.
    #[test]
    fn an_estimate_is_drawn_from_eight_points_on() {
        let camera = Camera {
            lat: 35.0_f64.to_radians(),
            lon: 139.0_f64.to_radians(),
            width_m: 100.0,
        };
        let size = egui::vec2(800.0, 500.0);
        let projection = Projection::new(camera, egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let place = Geodetic::from_raw([camera.lat, camera.lon, 0.0]);
        let middle = geodetic_to_ecef(&place).into_array();
        let drawn = |points: f64| {
            let radius = points * projection.metres_per_point_at(middle);
            let around = Around {
                middle,
                estimate: Estimate::Reported(radius as f32),
                color: egui::Color32::RED,
            };
            let mut out = Vec::new();
            shapes_of(&projection, around, &mut out);
            !out.is_empty()
        };
        assert!(!drawn(7.9), "K9 7.9");
        assert!(drawn(8.1), "K9 8.1");
    }

    // The estimate of the first line of the file of the single point solution of the
    // checks: half axes 4.201537799 m and 3.858606039 m, the long one 92.166042 deg
    // from east to north. Its far point is that far, and nearly north of the middle.
    #[test]
    fn the_points_of_an_ellipse_lie_on_it() {
        let place = Geodetic::from_raw([35.0_f64.to_radians(), 139.0_f64.to_radians(), 0.0]);
        let middle = geodetic_to_ecef(&place).into_array();
        let axes = Estimate::ellipse(1.5766, 1.7163, -0.1320)
            .axes()
            .expect("an ellipse");
        let offsets: Vec<[f64; 3]> = ellipse(middle, axes)
            .iter()
            .map(|point| {
                let delta = std::array::from_fn(|i| point[i] - middle[i]);
                ecef_to_enu(&place, &rtklib2_core::coord::EcefVector::from_raw(delta)).into_array()
            })
            .collect();
        assert_eq!(offsets.len(), 64);
        let far = offsets
            .iter()
            .copied()
            .max_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
            .expect("points");
        let distance = far[0].hypot(far[1]);
        assert!((distance - 4.2015).abs() < 0.001, "{distance}");
        let turn = far[1].atan2(far[0]).to_degrees().rem_euclid(180.0);
        assert!((turn - 92.166).abs() < 0.1, "{turn}");
    }
}
