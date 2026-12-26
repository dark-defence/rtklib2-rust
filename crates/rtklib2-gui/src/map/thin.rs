//! Which points of a track the map draws. The view is cut into square cells of
//! [`CELL_PT`] points, and a cell keeps the place of the first point that falls into it
//! and the worst kind of solution of all of them: every point in the view lies in a
//! marked cell, so neither a single far point nor a single bad one disappears. Points
//! that follow each other and lie in different cells are joined by a line, as long as
//! that shows a way and not a cloud.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use eframe::egui::{Pos2, Rect};

use crate::map::projection::{Camera, Projection};
use crate::map::world::Ball;
use crate::series::rank;
use crate::track::{BLOCK_POINTS, Block, Gaps, SolutionKind, Track, TrackPoint};

/// The side of a cell (points, start value, `untested`).
pub(crate) const CELL_PT: f32 = 2.0;

/// The most marks of all shown tracks together (start value, `untested`).
pub(crate) const MARKS_MAX: usize = 20_000;

/// The most line pieces of all shown tracks together (start value, `untested`).
pub(crate) const LINES_MAX: usize = 5_000;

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
    /// For each mark the worst kind of the points in its cell.
    pub(crate) kinds: Vec<SolutionKind>,
    /// For each mark the number of the first point of its cell, counted from the first
    /// point that the track ever held: it stays when old points leave.
    pub(crate) points: Vec<u64>,
    /// Line pieces between marks.
    pub(crate) lines: Vec<[Pos2; 2]>,
    /// The side of the cells of the marks (points): [`CELL_PT`], or a power of two times
    /// it when there would be too many marks.
    pub(crate) cell_pt: f32,
}

/// The mark of a cell: the place and the number of its first point, the worst kind of
/// its points, and the cell.
#[derive(Clone, Copy)]
struct Cell {
    pos: Pos2,
    first: u64,
    kind: SolutionKind,
    x: u32,
    y: u32,
}

/// The kind that says less about a position: the one that a mark of both shows.
fn worse(a: SolutionKind, b: SolutionKind) -> SolutionKind {
    if rank(b) < rank(a) { b } else { a }
}

/// What a kept drawing was made for.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    /// The number of the track.
    id: u64,
    camera: Camera,
    rect: Rect,
    /// The old points that had left the track.
    dropped: u64,
    limits: Limits,
}

/// The drawing of one track, kept from frame to frame.
pub(crate) struct Kept {
    key: Key,
    revision: u64,
    len: usize,
    drawing: Drawing,
    thinned: Thinned,
}

impl Kept {
    /// What the map draws of `track` in the view of `camera`. While the track, the view
    /// and the limits stay, only the points that are new since the last call are put on
    /// the screen. `slot` keeps the work between the calls.
    pub(crate) fn update<'a>(
        slot: &'a mut Option<Kept>,
        camera: Camera,
        projection: &Projection,
        track: &Track,
        limits: Limits,
    ) -> &'a Thinned {
        let key = Key {
            id: track.id(),
            camera,
            rect: projection.rect(),
            dropped: track.dropped(),
            limits,
        };
        let same = slot.take().filter(|kept| kept.key == key);
        let kept = match same {
            Some(mut kept) => {
                #[cfg(test)]
                {
                    kept.drawing.projected = 0;
                }
                if kept.revision != track.revision() {
                    kept.drawing.add_from(projection, track, kept.len);
                    kept.thinned = kept.drawing.thinned();
                }
                kept
            }
            None => {
                let drawing = Drawing::new(projection, track, limits);
                let thinned = drawing.thinned();
                Kept {
                    key,
                    revision: 0,
                    len: 0,
                    drawing,
                    thinned,
                }
            }
        };
        let kept = slot.insert(Kept {
            revision: track.revision(),
            len: track.len(),
            ..kept
        });
        &kept.thinned
    }

    /// What the last call gave, when it was for the track with the number `id`.
    pub(crate) fn drawn(&self, id: u64) -> Option<&Thinned> {
        (self.key.id == id).then_some(&self.thinned)
    }

    /// The marks of the last call.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn marks(&self) -> &[Pos2] {
        &self.thinned.marks
    }

    /// The points that the last call put on the screen.
    #[cfg(test)]
    pub(crate) fn projected(&self) -> usize {
        self.drawing.projected
    }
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
    gaps: Gaps,
    /// The number of the next point, as in [`Thinned::points`].
    next: u64,
    /// The points that were put on the screen.
    #[cfg(test)]
    projected: usize,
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
            gaps: Gaps::default(),
            next: track.dropped(),
            #[cfg(test)]
            projected: 0,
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
                self.gaps.follows(point.time());
            }
            self.next += points.len() as u64;
            self.last = None;
        } else if self.in_one_cell(projection, ball, points) {
            // The first point marks the cell of all of them.
            self.add(projection, &points[0]);
            let mut worst = points[0].kind();
            for point in &points[1..] {
                self.gaps.follows(point.time());
                worst = worse(worst, point.kind());
            }
            self.next += points.len() as u64 - 1;
            if let Some(i) = self.last {
                let cell = &mut self.cells[i as usize];
                cell.kind = worse(cell.kind, worst);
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

    /// Adds the next point: its mark, and the line from the point before.
    fn add(&mut self, projection: &Projection, point: &TrackPoint) {
        let joined = self.gaps.follows(point.time());
        let cell = self.mark(projection, point.ground(), point.kind());
        if joined
            && let (Some(a), Some(b)) = (self.last, cell)
            && a != b
        {
            self.pair(a, b);
        }
        self.last = cell;
        self.next += 1;
    }

    /// The cell of the ground point `p` of kind `kind`, which gets a mark when it has
    /// none. `None` when the point is not in the view.
    fn mark(&mut self, projection: &Projection, p: [f64; 3], kind: SolutionKind) -> Option<u32> {
        #[cfg(test)]
        {
            self.projected += 1;
        }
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
            let first = self.next;
            self.cells.push(Cell {
                pos,
                first,
                kind,
                x,
                y,
            });
        }
        let kept = &mut self.cells[*cell as usize];
        kept.kind = worse(kept.kind, kind);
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

    /// Adds the points after the first `len` ones of `track`. Every block but the newest
    /// is full, so the first new point is found at once.
    fn add_from(&mut self, projection: &Projection, track: &Track, len: usize) {
        let mut skip = len % BLOCK_POINTS;
        for block in track.blocks().skip(len / BLOCK_POINTS) {
            for point in &block.points()[skip..] {
                self.add(projection, point);
            }
            skip = 0;
        }
    }

    /// What the map draws: with larger cells while there are too many marks.
    pub(crate) fn thinned(&self) -> Thinned {
        let mut side = 1;
        let mut marks: Vec<Pos2> = self.cells.iter().map(|cell| cell.pos).collect();
        let mut kinds: Vec<SolutionKind> = self.cells.iter().map(|cell| cell.kind).collect();
        let mut points: Vec<u64> = self.cells.iter().map(|cell| cell.first).collect();
        while marks.len() > self.limits.marks {
            side *= 2;
            let mut taken = HashMap::new();
            (marks, kinds, points) = (Vec::new(), Vec::new(), Vec::new());
            for cell in &self.cells {
                match taken.entry((cell.x / side, cell.y / side)) {
                    Entry::Vacant(free) => {
                        free.insert(marks.len());
                        marks.push(cell.pos);
                        kinds.push(cell.kind);
                        points.push(cell.first);
                    }
                    Entry::Occupied(kept) => {
                        let i = *kept.get();
                        kinds[i] = worse(kinds[i], cell.kind);
                    }
                }
            }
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
            kinds,
            points,
            cell_pt: CELL_PT * side as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use eframe::egui::Vec2;
    use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef, geodetic_to_ecef};
    use rtklib2_core::time::Time;

    use super::*;
    use crate::map::projection::Camera;
    use crate::track::{LIVE_POINTS_MAX, SolutionKind, TrackOrigin, TrackStore};

    /// The made-up place of the tracks (deg).
    const LAT: f64 = -10.0;
    const LON: f64 = -20.0;

    /// A view of 1000 x 620 points over the made-up place.
    fn view(width_m: f64) -> Projection {
        let camera = Camera {
            lat: LAT.to_radians(),
            lon: LON.to_radians(),
            width_m,
        };
        let size = Vec2::new(1000.0, 620.0);
        Projection::new(camera, Rect::from_min_size(Pos2::new(30.0, 40.0), size))
    }

    /// The position `east` and `north` metres from the made-up place.
    fn position(east: f64, north: f64) -> [f64; 3] {
        let place = Geodetic::from_raw([LAT.to_radians(), LON.to_radians(), 0.0]);
        let offset = enu_to_ecef(&place, &EnuVector::from_raw([east, north, 0.0])).into_array();
        let origin = geodetic_to_ecef(&place).into_array();
        std::array::from_fn(|i| origin[i] + offset[i])
    }

    /// A track of these points, `east`, `north` and time in seconds from a made-up start.
    fn track_of(points: impl IntoIterator<Item = (f64, f64, Option<f64>)>) -> TrackStore {
        let start = Time::from_gps_week(2399, 1000.0).expect("a time");
        let now = Instant::now();
        let mut store = TrackStore::default();
        for (east, north, seconds) in points {
            let time = seconds.map(|s| start + s);
            let point = TrackPoint::new(time, position(east, north), SolutionKind::Single);
            store.push(TrackOrigin::RAW, point, now);
        }
        store
    }

    fn thinned(projection: &Projection, store: &TrackStore, limits: Limits) -> Thinned {
        Drawing::new(projection, &store.tracks()[0], limits).thinned()
    }

    /// A repeatable place within `radius` metres.
    fn scattered(i: u32, radius: f64) -> (f64, f64) {
        // The golden angle and a square root spread the points over the disc.
        let angle = f64::from(i) * 2.399_963_229_728_653;
        let distance = radius * (f64::from(i % 997) / 997.0).sqrt();
        (distance * angle.cos(), distance * angle.sin())
    }

    // 864,000 points are a day at 10 a second. One point jumps 6 m to the east.
    #[test]
    fn a_single_jump_keeps_its_mark() {
        let points = (0..864_000u32).map(|i| {
            let (east, north) = if i == 400_000 {
                (6.0, 0.0)
            } else {
                scattered(i, 1.0)
            };
            (east, north, None)
        });
        let store = track_of(points);
        for width in [14.0, 20_000_000.0] {
            let projection = view(width);
            let out = thinned(&projection, &store, Limits::shared(1));
            let jump = projection
                .to_screen(TrackPoint::new(None, position(6.0, 0.0), SolutionKind::Single).ground())
                .expect("seen");
            let near = out.marks.iter().any(|m| m.distance(jump) <= 2.0 * CELL_PT);
            assert!(near, "{width}: {} marks", out.marks.len());
            assert!(out.marks.len() <= MARKS_MAX);
        }
    }

    // Each point in the view lies in the cell of some mark.
    #[test]
    fn every_point_in_the_view_lies_in_a_marked_cell() {
        let points = (0..10_000u32).map(|i| {
            let (east, north) = scattered(i, 300.0);
            (east, north, None)
        });
        let store = track_of(points);
        for width in [5.0, 100.0, 1_000.0, 100_000.0, 20_000_000.0] {
            let projection = view(width);
            let out = thinned(&projection, &store, Limits::shared(1));
            assert_eq!(out.cell_pt, CELL_PT, "{width}");
            let rect = projection.rect();
            let cell = |pos: Pos2| {
                let p = (pos - rect.min) / CELL_PT;
                (p.x.floor() as i32, p.y.floor() as i32)
            };
            let marked: HashSet<_> = out.marks.iter().map(|&m| cell(m)).collect();
            let mut inside = 0;
            for point in store.tracks()[0].points() {
                let pos = projection.to_screen(point.ground()).expect("seen");
                if rect.contains(pos) {
                    assert!(marked.contains(&cell(pos)), "{width}: {pos:?}");
                    inside += 1;
                }
            }
            assert!(inside > 0, "{width}");
        }
    }

    // A day of points stays within the limits, alone and as one of three tracks.
    #[test]
    fn the_marks_stay_within_their_limit() {
        let points = (0..864_000u32).map(|i| {
            let (east, north) = scattered(i, 8.0);
            (east, north, None)
        });
        let store = track_of(points);
        for width in [0.05, 1.0, 14.0, 100.0, 5_000.0, 20_000_000.0] {
            for tracks in [1, 3] {
                let limits = Limits::shared(tracks);
                let out = thinned(&view(width), &store, limits);
                assert!(out.marks.len() <= limits.marks, "{width} {tracks}");
                assert!(out.marks.len() * tracks <= MARKS_MAX, "{width} {tracks}");
                assert!(out.lines.len() <= limits.lines, "{width} {tracks}");
            }
        }
        let out = thinned(&view(14.0), &store, Limits::shared(3));
        assert!(out.cell_pt > CELL_PT, "{}", out.marks.len());
    }

    // A way has a line; a cloud of the same number of points has none.
    #[test]
    fn a_way_has_a_line_and_a_cloud_has_none() {
        let projection = view(1_000.0);
        let way = track_of((0..300).map(|i| (f64::from(i) * 2.5 - 375.0, 0.0, Some(f64::from(i)))));
        assert_eq!(
            thinned(&projection, &way, Limits::shared(1)).lines.len(),
            299
        );
        let cloud = track_of((0..4_000u32).map(|i| {
            let (east, north) = scattered(i, 30.0);
            (east, north, Some(f64::from(i)))
        }));
        let out = thinned(&projection, &cloud, Limits::shared(1));
        assert!(
            out.lines.is_empty(),
            "{} {}",
            out.lines.len(),
            out.marks.len()
        );
    }

    // A step 5.4 times the step before is still a line, 5.6 times is a gap. A point out of
    // the view and a time on one side only also cut the line.
    #[test]
    fn a_gap_in_time_or_in_sight_cuts_the_line() {
        let projection = view(1_000.0);
        let lines = |points: &[(f64, Option<f64>)]| {
            let store = track_of(points.iter().map(|&(east, t)| (east, 0.0, t)));
            thinned(&projection, &store, Limits::shared(1)).lines.len()
        };
        let steps = |last| {
            [
                (0.0, Some(0.0)),
                (10.0, Some(1.0)),
                (20.0, Some(1.0 + last)),
            ]
        };
        assert_eq!(lines(&steps(5.4)), 2);
        assert_eq!(lines(&steps(5.6)), 1);
        assert_eq!(lines(&[(0.0, None), (10.0, None), (20.0, None)]), 2);
        assert_eq!(lines(&[(0.0, Some(0.0)), (10.0, None)]), 0);
        let out_of_view = [(0.0, None), (10.0, None), (900.0, None), (20.0, None)];
        assert_eq!(lines(&out_of_view), 1);
    }

    // One full block at one place is at most two cells; a block behind the Earth gives
    // nothing.
    #[test]
    fn a_small_block_gives_few_marks_and_a_hidden_one_none() {
        let store = track_of((0..256).map(|i| (f64::from(i) * 1e-4, 0.0, None)));
        let out = thinned(&view(1_000.0), &store, Limits::shared(1));
        assert!((1..=2).contains(&out.marks.len()), "{}", out.marks.len());
        let camera = Camera {
            lat: 10f64.to_radians(),
            lon: 160f64.to_radians(),
            width_m: 17_000_000.0,
        };
        let projection = Projection::new(camera, view(1.0).rect());
        assert_eq!(thinned(&projection, &store, Limits::shared(1)).marks, []);
    }

    // A block on both sides of the horizon: the ball test keeps it, and each point is
    // tested. From 17,000 km the horizon lies 73.97 degrees from the target. The hidden
    // point would fall into a cell of its own, apart from the seen one.
    #[test]
    fn a_point_behind_the_horizon_has_no_mark() {
        let now = Instant::now();
        let mut store = TrackStore::default();
        for lon in [70.0, 100.0f64] {
            let place = Geodetic::from_raw([0.0, lon.to_radians(), 0.0]);
            let ecef = geodetic_to_ecef(&place).into_array();
            let point = TrackPoint::new(None, ecef, SolutionKind::Single);
            store.push(TrackOrigin::RAW, point, now);
        }
        let seen_from = |lon: f64| {
            let camera = Camera {
                lat: 0.0,
                lon: lon.to_radians(),
                width_m: 17_000_000.0,
            };
            let projection = Projection::new(camera, view(1.0).rect());
            thinned(&projection, &store, Limits::shared(1))
        };
        let out = seen_from(0.0);
        assert_eq!((out.marks.len(), out.lines.len()), (1, 0));
        assert_eq!(seen_from(80.0).marks.len(), 2);
    }

    /// A track of points of these kinds, each `east` metres from the made-up place.
    fn kinds_at(points: impl IntoIterator<Item = (f64, SolutionKind)>) -> TrackStore {
        let now = Instant::now();
        let mut store = TrackStore::default();
        for (east, kind) in points {
            let point = TrackPoint::new(None, position(east, 0.0), kind);
            store.push(TrackOrigin::RAW, point, now);
        }
        store
    }

    // The points are 1.4 points of the view apart: one cell, but too wide for the short
    // way of a block.
    #[test]
    fn a_cell_shows_its_worst_kind_at_the_place_of_its_first_point() {
        use SolutionKind::{Corrected, Fix, Float, Other, Single};
        let projection = view(1_000.0);
        let first = projection
            .to_screen(TrackPoint::new(None, position(0.2, 0.0), Fix).ground())
            .expect("seen");
        for (kinds, worst) in [
            ([Fix, Single, Fix], Single),
            ([Float, Corrected, Fix], Corrected),
            ([Fix, Other, Single], Other),
            ([Float, Fix, Float], Float),
        ] {
            let points = [0.2, 1.6, 0.2].into_iter().zip(kinds);
            let store = kinds_at(points);
            let drawing = Drawing::new(&projection, &store.tracks()[0], Limits::shared(1));
            assert_eq!(drawing.projected, 3, "{kinds:?}");
            let out = drawing.thinned();
            assert_eq!(out.marks, [first], "{kinds:?}");
            assert_eq!(out.kinds, [worst], "{kinds:?}");
        }
    }

    // A full block in one cell takes the short way; one float point is its last one.
    #[test]
    fn a_block_in_one_cell_shows_the_kind_of_its_last_bad_point() {
        let store = kinds_at((0..BLOCK_POINTS).map(|i| {
            let last = i + 1 == BLOCK_POINTS;
            (
                0.0,
                if last {
                    SolutionKind::Float
                } else {
                    SolutionKind::Fix
                },
            )
        }));
        let projection = view(1_000.0);
        let mut drawing = Drawing::new(&projection, &store.tracks()[0], Limits::shared(1));
        assert_eq!(drawing.thinned().kinds, [SolutionKind::Float]);
        // The block was not put on the screen point by point.
        assert_eq!(std::mem::take(&mut drawing.projected), 1);
    }

    // 3 m are 3 points of this view: two cells of 2 pt, one of 4 pt.
    #[test]
    fn joined_cells_show_their_worst_kind() {
        let store = kinds_at([(0.5, SolutionKind::Fix), (3.5, SolutionKind::Other)]);
        let projection = view(1_000.0);
        let apart = thinned(&projection, &store, Limits::shared(1));
        assert_eq!(apart.kinds, [SolutionKind::Fix, SolutionKind::Other]);
        let limits = Limits { marks: 1, lines: 0 };
        let joined = thinned(&projection, &store, limits);
        assert_eq!(joined.kinds, [SolutionKind::Other]);
        assert_eq!(joined.marks, apart.marks[..1]);
        assert!(joined.cell_pt > CELL_PT);
    }

    // Each mark has the number of the first point of its cell, also when a block takes
    // the short way or lies out of sight, and also when cells are joined.
    #[test]
    fn a_mark_has_the_number_of_the_first_point_of_its_cell() {
        let block = BLOCK_POINTS as u64;
        let here = (0..BLOCK_POINTS).map(|_| (0.0, SolutionKind::Fix));
        let far = (0..BLOCK_POINTS).map(|_| (5e6, SolutionKind::Fix));
        let apart = [0.5, 9.0, 9.0, 20.0].map(|east| (east, SolutionKind::Fix));
        let store = kinds_at(here.chain(far).chain(apart));
        let projection = view(1_000.0);
        let out = thinned(&projection, &store, Limits::shared(1));
        let first = 2 * block;
        assert_eq!(out.points, [0, first + 1, first + 3]);
        let limits = Limits { marks: 1, lines: 0 };
        assert_eq!(thinned(&projection, &store, limits).points, [0]);
    }

    // The numbers go on when old points leave the track.
    #[test]
    fn the_numbers_of_the_marks_stay_when_old_points_leave() {
        let mut store = kinds_at(
            (0..3 * BLOCK_POINTS).map(|i| ((i / BLOCK_POINTS) as f64 * 9.0, SolutionKind::Fix)),
        );
        let projection = view(1_000.0);
        let block = BLOCK_POINTS as u64;
        let before = thinned(&projection, &store, Limits::shared(1)).points;
        assert_eq!(before, [0, block, 2 * block]);
        store.limit_to(2 * BLOCK_POINTS);
        let after = thinned(&projection, &store, Limits::shared(1)).points;
        assert_eq!(after, [block, 2 * block]);
    }

    /// The camera of [`view`].
    fn camera_of(width_m: f64, lat_deg: f64) -> (Camera, Projection) {
        let camera = Camera {
            lat: lat_deg.to_radians(),
            lon: LON.to_radians(),
            width_m,
        };
        (camera, Projection::new(camera, view(1.0).rect()))
    }

    fn push(store: &mut TrackStore, i: u32) {
        let (east, north) = scattered(i, 4.0 + f64::from(i % 7));
        let time = Time::from_gps_week(2399, f64::from(i)).expect("a time");
        let kind = SolutionKind::ALL[i as usize % SolutionKind::ALL.len()];
        let point = TrackPoint::new(Some(time), position(east, north), kind);
        store.push(TrackOrigin::RAW, point, Instant::now());
    }

    // The points are added one at a time, and after each step the kept result is that of
    // a drawing made at once: also when the camera moves, when the limits change and
    // when the oldest block leaves the track.
    #[test]
    fn added_points_give_what_a_new_drawing_gives() {
        let mut store = TrackStore::default();
        push(&mut store, 0);
        let mut slot = None;
        let mut check = |store: &TrackStore, width: f64, limits: Limits| {
            let (camera, projection) = camera_of(width, LAT);
            let track = &store.tracks()[0];
            let kept = Kept::update(&mut slot, camera, &projection, track, limits);
            assert_eq!(*kept, Drawing::new(&projection, track, limits).thinned());
        };
        for i in 1..1_000 {
            push(&mut store, i);
            let width = if i < 700 { 100.0 } else { 40.0 };
            let limits = Limits::shared(if i < 900 { 1 } else { 3 });
            check(&store, width, limits);
        }
        for i in 1_000..=LIVE_POINTS_MAX as u32 {
            push(&mut store, i);
        }
        assert!(store.tracks()[0].dropped() > 0);
        check(&store, 40.0, Limits::shared(3));
    }

    // A still camera costs only the new points.
    #[test]
    fn a_still_view_puts_only_new_points_on_the_screen() {
        let mut store = TrackStore::default();
        for i in 0..10_000 {
            push(&mut store, i);
        }
        let mut slot = None;
        let mut projected = |store: &TrackStore, width: f64| {
            let (camera, projection) = camera_of(width, LAT);
            let track = &store.tracks()[0];
            Kept::update(&mut slot, camera, &projection, track, Limits::shared(1));
            slot.as_ref().expect("kept").projected()
        };
        assert_eq!(projected(&store, 100.0), 10_000);
        for i in 10_000..10_010 {
            push(&mut store, i);
        }
        assert_eq!(projected(&store, 100.0), 10);
        assert_eq!(projected(&store, 100.0), 0);
        assert!(projected(&store, 90.0) <= 10_010);
    }
}
