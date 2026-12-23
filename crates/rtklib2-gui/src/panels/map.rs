//! The view Map: a globe that the user turns and zooms, with the built-in world map far
//! out and a grid in metres near the ground. It sends no request to a network. Each layer
//! is drawn by a function of its own, from the space behind the globe to the texts.

use eframe::egui;
use rtklib2_core::coord::geodetic_to_ecef;

use crate::map::projection::{Camera, FREE_TURN_WIDTH_M, Projection};
use crate::map::world::{self, Block, Chain, Piece, World};

/// The first target of the camera, latitude and longitude in degrees (start values,
/// `untested`).
const FIRST_TARGET_DEG: (f64, f64) = (20.0, 10.0);

/// The points of wheel travel that double or halve the width of the view (start value,
/// `untested`).
const WHEEL_DOUBLING_POINTS: f64 = 240.0;

/// The factor of the buttons for the width of the view.
const BUTTON_FACTOR: f64 = 2.0;

/// The width of the view up to which the world map is drawn in full, and the width at
/// which it is gone (m). Between the two it fades.
const WORLD_FULL_WIDTH_M: f64 = 100_000.0;
const WORLD_GONE_WIDTH_M: f64 = 30_000.0;

/// Rivers are drawn below this width of the view (m, start value, `untested`).
const RIVER_WIDTH_M: f64 = 9_000_000.0;

/// The points of the circle of the edge of the globe.
const EDGE_POINTS: usize = 360;

/// The radius of the glow around the globe and of the light middle of the sea, as parts
/// of the radius of the edge (start values, `untested`).
const GLOW_RADIUS: f32 = 1.04;
const SEA_MIDDLE_RADIUS: f32 = 0.7;

/// A point of a line that lies nearer than this to the last drawn one is left out
/// (points).
const LINE_STEP_POINTS: f32 = 0.7;

/// The width of the lines of the map (points).
const LINE_WIDTH: f32 = 1.0;

/// The colours of the map in one theme (start values, `untested`).
#[derive(Clone, Copy)]
struct Palette {
    space: egui::Color32,
    sea_middle: egui::Color32,
    sea_edge: egui::Color32,
    land: egui::Color32,
    lake: egui::Color32,
    coast: egui::Color32,
    river: egui::Color32,
    glow: egui::Color32,
    ground_near: egui::Color32,
}

impl Palette {
    fn of(dark: bool) -> Palette {
        let rgb = egui::Color32::from_rgb;
        if dark {
            Palette {
                space: rgb(11, 13, 16),
                sea_middle: rgb(23, 50, 74),
                sea_edge: rgb(12, 28, 43),
                land: rgb(58, 68, 60),
                lake: rgb(27, 58, 85),
                coast: rgb(111, 130, 114),
                river: rgb(36, 80, 111),
                glow: rgb(46, 111, 163),
                ground_near: rgb(21, 26, 31),
            }
        } else {
            Palette {
                space: rgb(238, 241, 244),
                sea_middle: rgb(196, 220, 236),
                sea_edge: rgb(157, 189, 212),
                land: rgb(241, 239, 230),
                lake: rgb(185, 214, 233),
                coast: rgb(142, 156, 147),
                river: rgb(163, 198, 221),
                glow: rgb(214, 230, 242),
                ground_near: rgb(243, 242, 238),
            }
        }
    }
}

/// The state of the view. It stays when the user changes the view and when a connection
/// starts or ends.
#[derive(Default)]
pub(crate) struct MapView {
    /// The camera; `None` until the first frame, which knows the size of the view.
    pub(crate) camera: Option<Camera>,
    /// The ground point under the pointer at the press, while it is dragged.
    grab: Option<[f64; 3]>,
    /// The shapes of the globe of the last frame.
    kept: Option<Kept>,
}

/// The shapes of the globe, with what they were made for.
struct Kept {
    camera: Camera,
    rect: egui::Rect,
    dark: bool,
    shapes: Vec<egui::Shape>,
}

/// What the buttons ask for.
#[derive(Default)]
struct Buttons {
    whole_earth: bool,
    closer: bool,
    farther: bool,
}

fn buttons(ui: &mut egui::Ui) -> Buttons {
    ui.horizontal(|ui| Buttons {
        whole_earth: ui.button("Whole Earth").clicked(),
        closer: ui.button("+").on_hover_text("Zoom in").clicked(),
        farther: ui.button("-").on_hover_text("Zoom out").clicked(),
    })
    .inner
}

impl MapView {
    /// Draws the view in the rest of `ui` and does what the user asks for.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let buttons = buttons(ui);
        let size = ui.available_size();
        if size.x < 1.0 || size.y < 1.0 {
            return;
        }
        let (response, painter) = ui.allocate_painter(size, egui::Sense::click_and_drag());
        let rect = response.rect;
        let mut camera = self.camera.unwrap_or_else(|| {
            let (lat, lon) = FIRST_TARGET_DEG;
            Camera::whole_earth(lat.to_radians(), lon.to_radians(), rect.size())
        });
        if buttons.whole_earth {
            camera = Camera::whole_earth(camera.lat, camera.lon, rect.size());
        }
        if buttons.closer {
            camera.zoom(1.0 / BUTTON_FACTOR, rect.center(), rect);
        }
        if buttons.farther {
            camera.zoom(BUTTON_FACTOR, rect.center(), rect);
        }
        self.drag(ui, &response, &mut camera);
        wheel(ui, &response, &mut camera);
        self.camera = Some(camera);
        let projection = Projection::new(camera, rect);
        let dark = ui.visuals().dark_mode;
        painter.extend(self.globe(camera, &projection, dark));
    }

    /// The shapes of the globe: made again only when the camera, the rectangle or the
    /// theme changed.
    fn globe(&mut self, camera: Camera, projection: &Projection, dark: bool) -> Vec<egui::Shape> {
        let rect = projection.rect();
        let kept = self.kept.take();
        let kept = kept.filter(|k| (k.camera, k.rect, k.dark) == (camera, rect, dark));
        let kept = kept.unwrap_or_else(|| Kept {
            camera,
            rect,
            dark,
            shapes: globe_shapes(projection, Palette::of(dark)),
        });
        let shapes = kept.shapes.clone();
        self.kept = Some(kept);
        shapes
    }

    /// Turns the globe while the pointer drags it: the ground point of the press stays
    /// under the pointer. A press beside the globe, or a very wide view, turns by angle.
    fn drag(&mut self, ui: &egui::Ui, response: &egui::Response, camera: &mut Camera) {
        let rect = response.rect;
        if response.drag_started_by(egui::PointerButton::Primary) {
            let press = ui.input(|i| i.pointer.press_origin());
            self.grab = press
                .filter(|_| camera.width_m <= FREE_TURN_WIDTH_M)
                .and_then(|pos| Projection::new(*camera, rect).ground_at(pos))
                .map(|place| geodetic_to_ecef(&place).into_array());
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            match (self.grab, response.interact_pointer_pos()) {
                (Some(grab), Some(pos)) => camera.keep_under(grab, pos, rect),
                _ => camera.turn_by(response.drag_delta(), rect),
            }
        }
        if response.drag_stopped() {
            self.grab = None;
        }
    }
}

/// Zooms at the pointer by the wheel or a pinch, when the pointer is over the view.
fn wheel(ui: &egui::Ui, response: &egui::Response, camera: &mut Camera) {
    let Some(pos) = response.hover_pos() else {
        return;
    };
    let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
    let factor = 2f64.powf(-f64::from(scroll) / WHEEL_DOUBLING_POINTS) / f64::from(pinch);
    if factor != 1.0 {
        camera.zoom(factor, pos, response.rect);
    }
}

/// How much of the world map shows at this width of the view, from 0 to 1.
fn world_alpha(width_m: f64) -> f32 {
    let part = (width_m - WORLD_GONE_WIDTH_M) / (WORLD_FULL_WIDTH_M - WORLD_GONE_WIDTH_M);
    part.clamp(0.0, 1.0) as f32
}

/// The layers of the globe, from the space behind it to the coasts.
fn globe_shapes(projection: &Projection, palette: Palette) -> Vec<egui::Shape> {
    let alpha = world_alpha(projection.width_m());
    let mut shapes = Vec::new();
    space(&mut shapes, projection, palette, alpha);
    if alpha > 0.0
        && let Ok(world) = world::built_in()
    {
        let fade = |colour: egui::Color32| colour.gamma_multiply(alpha);
        let edge = edge_on_screen(projection);
        glow(&mut shapes, edge.as_deref(), fade(palette.glow));
        sea(
            &mut shapes,
            projection,
            edge.as_deref(),
            fade(palette.sea_middle),
            fade(palette.sea_edge),
        );
        area(&mut shapes, projection, &world.land, fade(palette.land));
        area(&mut shapes, projection, &world.lakes, fade(palette.lake));
        rivers(&mut shapes, projection, world, fade(palette.river));
        coasts(&mut shapes, projection, world, fade(palette.coast));
    }
    shapes
}

/// The space behind the globe, and near the ground the colour of the ground.
fn space(shapes: &mut Vec<egui::Shape>, projection: &Projection, palette: Palette, alpha: f32) {
    let rect = projection.rect();
    shapes.push(egui::Shape::rect_filled(rect, 0.0, palette.space));
    if alpha < 1.0 {
        let ground = palette.ground_near.gamma_multiply(1.0 - alpha);
        shapes.push(egui::Shape::rect_filled(rect, 0.0, ground));
    }
}

/// The edge of the globe on the screen, or `None` when the globe fills the view.
fn edge_on_screen(projection: &Projection) -> Option<Vec<egui::Pos2>> {
    let rect = projection.rect();
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ];
    if corners.iter().all(|&c| projection.ground_at(c).is_some()) {
        return None;
    }
    let edge = projection.edge_of_globe(EDGE_POINTS);
    Some(
        edge.into_iter()
            .filter_map(|p| projection.to_screen(p))
            .collect(),
    )
}

/// Adds the band between two rings of the same count of points.
fn band(
    mesh: &mut egui::Mesh,
    inner: &[egui::Pos2],
    outer: &[egui::Pos2],
    colours: [egui::Color32; 2],
) {
    let first = mesh.vertices.len() as u32;
    let count = inner.len() as u32;
    for (&a, &b) in inner.iter().zip(outer) {
        mesh.colored_vertex(a, colours[0]);
        mesh.colored_vertex(b, colours[1]);
    }
    for i in 0..count {
        let (a, b) = (first + 2 * i, first + 2 * ((i + 1) % count));
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(b, a + 1, b + 1);
    }
}

/// The middle of a ring and the ring scaled around it.
fn scaled(ring: &[egui::Pos2], factor: f32) -> (egui::Pos2, Vec<egui::Pos2>) {
    let sum = ring
        .iter()
        .fold(egui::Vec2::ZERO, |sum, p| sum + p.to_vec2());
    let middle = (sum / ring.len().max(1) as f32).to_pos2();
    let ring = ring
        .iter()
        .map(|&p| middle + (p - middle) * factor)
        .collect();
    (middle, ring)
}

fn glow(shapes: &mut Vec<egui::Shape>, edge: Option<&[egui::Pos2]>, colour: egui::Color32) {
    let Some(edge) = edge else {
        return;
    };
    let (_, outer) = scaled(edge, GLOW_RADIUS);
    let mut mesh = egui::Mesh::default();
    band(
        &mut mesh,
        edge,
        &outer,
        [colour, egui::Color32::TRANSPARENT],
    );
    shapes.push(egui::Shape::mesh(mesh));
}

/// The sea: the disc of the globe, light in the middle and dark at its edge.
fn sea(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    edge: Option<&[egui::Pos2]>,
    middle_colour: egui::Color32,
    edge_colour: egui::Color32,
) {
    let Some(edge) = edge else {
        shapes.push(egui::Shape::rect_filled(
            projection.rect(),
            0.0,
            middle_colour,
        ));
        return;
    };
    let (middle, inner) = scaled(edge, SEA_MIDDLE_RADIUS);
    let mut mesh = egui::Mesh::default();
    band(&mut mesh, &inner, edge, [middle_colour, edge_colour]);
    let centre = mesh.vertices.len() as u32;
    mesh.colored_vertex(middle, middle_colour);
    let count = inner.len() as u32;
    for i in 0..count {
        // The inner ring is every second vertex of the band.
        mesh.add_triangle(centre, 2 * i, 2 * ((i + 1) % count));
    }
    shapes.push(egui::Shape::mesh(mesh));
}

/// The triangles of the land or of the lakes as one mesh. A triangle with corners on
/// both sides of the horizon is cut there.
fn area(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    blocks: &[Block],
    colour: egui::Color32,
) {
    let mut mesh = egui::Mesh::default();
    for block in blocks {
        if !projection.shows(block.ball.middle, block.ball.radius_m) {
            continue;
        }
        let horizon: Vec<f64> = block
            .places
            .iter()
            .map(|&p| projection.horizon(p))
            .collect();
        let mut vertex: Vec<Option<u32>> = vec![None; block.places.len()];
        let add = |mesh: &mut egui::Mesh, p: [f64; 3]| {
            projection.to_screen(p).map(|pos| {
                mesh.colored_vertex(pos, colour);
                mesh.vertices.len() as u32 - 1
            })
        };
        for triangle in &block.triangles {
            let corners = triangle.map(|i| i as usize);
            let seen = corners.map(|i| horizon[i] > 0.0);
            let mut ring = [0; 4];
            let mut len = 0;
            for k in 0..3 {
                let (a, b) = (corners[k], corners[(k + 1) % 3]);
                if seen[k] {
                    vertex[a] = vertex[a].or_else(|| add(&mut mesh, block.places[a]));
                    if let Some(index) = vertex[a] {
                        ring[len] = index;
                        len += 1;
                    }
                }
                if seen[k] != seen[(k + 1) % 3] {
                    let t = horizon[a] / (horizon[a] - horizon[b]);
                    let (p, q) = (block.places[a], block.places[b]);
                    let cut = std::array::from_fn(|n| p[n] + (q[n] - p[n]) * t);
                    if let Some(index) = add(&mut mesh, cut) {
                        ring[len] = index;
                        len += 1;
                    }
                }
            }
            for k in 2..len {
                mesh.add_triangle(ring[0], ring[k - 1], ring[k]);
            }
        }
    }
    shapes.push(egui::Shape::mesh(mesh));
}

/// The line through `places` on the ellipsoid: cut at the horizon, without points that
/// lie too near to each other.
fn line(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    places: impl Iterator<Item = [f64; 3]>,
    stroke: egui::Stroke,
) {
    let mut run: Vec<egui::Pos2> = Vec::new();
    // The last point that was left out, to end a run with it.
    let mut skipped = None;
    let mut before: Option<([f64; 3], f64)> = None;
    let mut end = |run: &mut Vec<egui::Pos2>, last: Option<egui::Pos2>| {
        run.extend(last);
        if run.len() > 1 {
            shapes.push(egui::Shape::line(std::mem::take(run), stroke));
        }
        run.clear();
    };
    for p in places {
        let h = projection.horizon(p);
        if let Some((q, g)) = before
            && (g > 0.0) != (h > 0.0)
        {
            let t = g / (g - h);
            let cut = std::array::from_fn(|i| q[i] + (p[i] - q[i]) * t);
            let cut = projection.to_screen(cut);
            if g > 0.0 {
                skipped = None;
                end(&mut run, cut);
            } else {
                run.extend(cut);
            }
        }
        before = Some((p, h));
        if h <= 0.0 {
            continue;
        }
        let Some(pos) = projection.to_screen(p) else {
            continue;
        };
        if run
            .last()
            .is_some_and(|last| last.distance(pos) < LINE_STEP_POINTS)
        {
            skipped = Some(pos);
        } else {
            run.push(pos);
            skipped = None;
        }
    }
    end(&mut run, skipped);
}

fn rivers(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    world: &World,
    colour: egui::Color32,
) {
    if projection.width_m() >= RIVER_WIDTH_M {
        return;
    }
    let stroke = egui::Stroke::new(LINE_WIDTH, colour);
    for Piece { places, ball } in &world.rivers {
        if projection.shows(ball.middle, ball.radius_m) {
            line(shapes, projection, places.iter().copied(), stroke);
        }
    }
}

fn coasts(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    world: &World,
    colour: egui::Color32,
) {
    let stroke = egui::Stroke::new(LINE_WIDTH, colour);
    for block in world.land.iter().chain(&world.lakes) {
        if !projection.shows(block.ball.middle, block.ball.radius_m) {
            continue;
        }
        for Chain { indices, ball } in &block.coast {
            if projection.shows(ball.middle, ball.radius_m) {
                let places = indices.iter().map(|&i| block.places[i as usize]);
                line(shapes, projection, places, stroke);
            }
        }
    }
}
