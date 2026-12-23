//! Which points of a track the map draws. The view is cut into square cells of
//! [`CELL_PT`] points, and a cell keeps the first point that falls into it: every point
//! in the view lies in a marked cell, so a single far point never disappears. Points
//! that follow each other and lie in different cells are joined by a line, as long as
//! that shows a way and not a cloud.

use std::collections::HashSet;

use eframe::egui::{Pos2, Rect};
use rtklib2_core::time::Time;

use crate::map::projection::Projection;
use crate::map::world::Ball;
use crate::track::{Block, Track, TrackPoint};

/// The side of a cell (points, start value, `untested`).
pub(crate) const CELL_PT: f32 = 2.0;

/// The most marks of all shown tracks together (start value, `untested`).
pub(crate) const MARKS_MAX: usize = 20_000;

/// The most line pieces of all shown tracks together (start value, `untested`).
pub(crate) const LINES_MAX: usize = 5_000;

/// A time step longer than this many times the step before is a gap, and no line crosses
/// it (start value, `untested`).
const GAP_STEPS: f64 = 5.5;

/// The shortest step before that counts for a gap (s).
const STEP_MIN_S: f64 = 0.05;

/// The margin of the radius of a block on the screen over its size at the target, for the
/// perspective.
const RADIUS_MARGIN: f64 = 1.5;

/// The index of a cell without a mark.
const EMPTY: u32 = u32::MAX;

/// The most marks and line pieces of one track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) marks: usize,
    pub(crate) lines: usize,
}

impl Limits {
    /// The limits of each of `tracks` shown tracks.
    pub(crate) fn shared(tracks: usize) -> Limits {
        let tracks = tracks.max(1);
        Limits {
            marks: MARKS_MAX / tracks,
            lines: LINES_MAX / tracks,
        }
    }
}

/// What the map draws of one track.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Thinned {
    /// The screen places of the marks: one for each marked cell.
    pub(crate) marks: Vec<Pos2>,
    /// Line pieces between marks.
    pub(crate) lines: Vec<[Pos2; 2]>,
    /// The side of the cells of the marks (points): [`CELL_PT`], or a power of two times
    /// it when there would be too many marks.
    pub(crate) cell_pt: f32,
}

/// The mark of a cell: the place of its first point, and the cell.
#[derive(Clone, Copy)]
struct Cell {
    pos: Pos2,
    x: u32,
    y: u32,
}

/// The marks of one track in one view, with what is needed to add points to them.
pub(crate) struct Drawing {
    rect: Rect,
    limits: Limits,
    /// For each cell of the view the index into `cells`, or [`EMPTY`].
    grid: Vec<u32>,
    columns: usize,
    cells: Vec<Cell>,
    /// Pairs of cells that a line joins, each once; empty when there are too many.
    pairs: Vec<[u32; 2]>,
    paired: HashSet<(u32, u32)>,
    too_many_pairs: bool,
    /// The cell of the point before, when it lies in the view.
    last: Option<u32>,
    /// The time of the point before, and the last time step.
    time: Option<Time>,
    step: Option<f64>,
}

impl Drawing {
    /// The marks of all points of `track`.
    pub(crate) fn new(projection: &Projection, track: &Track, limits: Limits) -> Drawing {
        let rect = projection.rect();
        let columns = (rect.width() / CELL_PT) as usize + 1;
        let rows = (rect.height() / CELL_PT) as usize + 1;
        let mut drawing = Drawing {
            rect,
            limits,
            grid: vec![EMPTY; columns * rows],
            columns,
            cells: Vec::new(),
            pairs: Vec::new(),
            paired: HashSet::new(),
            too_many_pairs: false,
            last: None,
            time: None,
            step: None,
        };
        for block in track.blocks() {
            drawing.add_block(projection, block);
        }
        drawing
    }

    fn add_block(&mut self, projection: &Projection, block: &Block) {
        let ball = Ball::around(block.corners().into_iter());
        let points = block.points();
        if !projection.shows(ball.middle, ball.radius_m) {
            for point in points {
                self.follows(point.time());
            }
            self.last = None;
        } else if self.in_one_cell(projection, ball, points) {
            // The first point marks the cell of all of them.
            self.add(projection, &points[0]);
            for point in &points[1..] {
                self.follows(point.time());
            }
        } else {
            for point in points {
                self.add(projection, point);
            }
        }
    }

    /// Whether the block is smaller than a point on the screen and lies within one cell.
    fn in_one_cell(&self, projection: &Projection, ball: Ball, points: &[TrackPoint]) -> bool {
        let size = ball.radius_m / projection.metres_per_point();
        if 2.0 * size >= 1.0 {
            return false;
        }
        let seen = |point: Option<&TrackPoint>| {
            point.is_some_and(|p| projection.horizon(p.ground()) > 0.0)
        };
        let Some(middle) = projection.to_screen(ball.middle) else {
            return false;
        };
        let reach = eframe::egui::Vec2::splat((size * RADIUS_MARGIN) as f32);
        let (low, high) = (middle - reach, middle + reach);
        seen(points.first())
            && seen(points.last())
            && self.rect.contains(low)
            && self.rect.contains(high)
            && self.cell_of(low) == self.cell_of(high)
    }

    fn cell_of(&self, pos: Pos2) -> (u32, u32) {
        let x = (pos.x - self.rect.min.x) / CELL_PT;
        let y = (pos.y - self.rect.min.y) / CELL_PT;
        (x as u32, y as u32)
    }

    /// Takes the time of the next point; `false` when no line may lead to it from the
    /// point before.
    fn follows(&mut self, time: Option<Time>) -> bool {
        let joined = match (self.time, time) {
            (Some(before), Some(now)) => {
                let step = now - before;
                let longest = self.step.map(|s| GAP_STEPS * s.max(STEP_MIN_S));
                self.step = Some(step);
                longest.is_none_or(|longest| step <= longest)
            }
            (None, None) => true,
            _ => false,
        };
        self.time = time;
        joined
    }

    /// Adds the next point: its mark, and the line from the point before.
    fn add(&mut self, projection: &Projection, point: &TrackPoint) {
        let joined = self.follows(point.time());
        let cell = self.mark(projection, point.ground());
        if joined
            && let (Some(a), Some(b)) = (self.last, cell)
            && a != b
        {
            self.pair(a, b);
        }
        self.last = cell;
    }

    /// The cell of the ground point `p`, which gets a mark when it has none. `None` when
    /// the point is not in the view.
    fn mark(&mut self, projection: &Projection, p: [f64; 3]) -> Option<u32> {
        if projection.horizon(p) <= 0.0 {
            return None;
        }
        let pos = projection
            .to_screen(p)
            .filter(|&pos| self.rect.contains(pos))?;
        let (x, y) = self.cell_of(pos);
        let cell = &mut self.grid[y as usize * self.columns + x as usize];
        if *cell == EMPTY {
            *cell = self.cells.len() as u32;
            self.cells.push(Cell { pos, x, y });
        }
        Some(*cell)
    }

    fn pair(&mut self, a: u32, b: u32) {
        if self.too_many_pairs || !self.paired.insert((a.min(b), a.max(b))) {
            return;
        }
        self.pairs.push([a, b]);
        if self.pairs.len() > self.limits.lines {
            // The number only grows, so no line is drawn from now on.
            self.too_many_pairs = true;
            self.pairs = Vec::new();
            self.paired = HashSet::new();
        }
    }

    /// What the map draws: with larger cells while there are too many marks.
    pub(crate) fn thinned(&self) -> Thinned {
        let mut side = 1;
        let mut marks: Vec<Pos2> = self.cells.iter().map(|cell| cell.pos).collect();
        while marks.len() > self.limits.marks {
            side *= 2;
            let mut taken = HashSet::new();
            marks = self
                .cells
                .iter()
                .filter(|cell| taken.insert((cell.x / side, cell.y / side)))
                .map(|cell| cell.pos)
                .collect();
        }
        // Many pairs for few marks are a cloud, not a way.
        let way = side == 1 && self.pairs.len() <= 2 * marks.len() + 10;
        let pairs = if way { self.pairs.as_slice() } else { &[] };
        Thinned {
            lines: pairs
                .iter()
                .map(|pair| pair.map(|i| self.cells[i as usize].pos))
                .collect(),
            marks,
            cell_pt: CELL_PT * side as f32,
        }
    }
}
