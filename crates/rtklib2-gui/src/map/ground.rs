//! The ground map: what the user chose, which pictures of map services the view Map
//! shows for it, when they are asked for, and the texts that go with them.

use std::time::{Duration, Instant};

use eframe::egui::{Rect, TextureId};

use super::pictures::{Pictures, SourceState};
use super::projection::{Camera, Projection};
use super::source::{NAMES, ROADS, SATELLITE, STREETS, Source, TOPOGRAPHIC, TileId};
use super::tiles;

/// The heading of the choice in the left panel.
pub(crate) const HEADING: &str = "Ground map";

/// The rest of the camera after which the pictures of a view are asked for, and the
/// longest time without asking while it moves (start values, `untested`).
const REST: Duration = Duration::from_millis(150);
const MOVING_PERIOD: Duration = Duration::from_millis(500);

/// So long are pictures missing before the view says that it loads them.
const LOADING_AFTER: Duration = Duration::from_secs(1);

/// The map that lies under the tracks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Base {
    #[default]
    Satellite,
    Streets,
    Topographic,
    /// The world map that lies in the program.
    World,
}

impl Base {
    /// In the order of the menu.
    pub(crate) const ALL: [Base; 4] = [
        Base::Satellite,
        Base::Streets,
        Base::Topographic,
        Base::World,
    ];

    fn source(self) -> Option<&'static Source> {
        match self {
            Base::Satellite => Some(&SATELLITE),
            Base::Streets => Some(&STREETS),
            Base::Topographic => Some(&TOPOGRAPHIC),
            Base::World => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        self.source()
            .map_or("World, built in", |source| source.name)
    }

    /// The second line of the entry of the menu.
    pub(crate) fn detail(self) -> &'static str {
        self.source()
            .map_or("Natural Earth. No internet.", |source| source.service)
    }
}

/// The choice of the user. It stays until the program ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ground {
    pub(crate) base: Base,
    /// Names and borders over the satellite pictures.
    pub(crate) names: bool,
    /// Roads over the satellite pictures.
    pub(crate) roads: bool,
}

impl Default for Ground {
    fn default() -> Ground {
        Ground {
            base: Base::default(),
            names: true,
            roads: false,
        }
    }
}

impl Ground {
    /// The services in the order of drawing: the base, then what lies on it. The other
    /// maps have names and roads in their own pictures.
    pub(crate) fn layers(self) -> Vec<&'static Source> {
        let mut layers: Vec<&'static Source> = self.base.source().into_iter().collect();
        if self.base == Base::Satellite {
            layers.extend(self.roads.then_some(&ROADS));
            layers.extend(self.names.then_some(&NAMES));
        }
        layers
    }

    /// Whether the map looks dark, so that ink on it is light. It goes by the choice and
    /// not by the pictures that have arrived, so nothing flips while they load. The
    /// built-in map has the look of the theme, `theme_dark`.
    pub(crate) fn dark(self, theme_dark: bool) -> bool {
        self.base.source().map_or(theme_dark, |source| source.dark)
    }
}

/// A base picture has its full colour up to this many points for one of its pixels,
/// and is gone from the second (start values, `untested`).
const BASE_POINTS: (f64, f64) = (16.0, 64.0);

/// The same for names and roads, whose letters get unreadable sooner (start values,
/// `untested`).
const OVERLAY_POINTS: (f64, f64) = (4.0, 16.0);

/// Whether a closer picture than the one in view is to be expected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Closer {
    /// None: the tile has its own picture, the service has no finer one, or nothing
    /// is open.
    Absent,
    /// It is on its way.
    Coming,
    /// The service gives no answer, refuses or is busy.
    Held,
}

/// The text for a source of `provider` that gives no picture because of `state`.
fn failure_text(state: SourceState, provider: &str) -> Option<String> {
    let service = format!("map service of {provider}");
    match state {
        SourceState::Working => None,
        SourceState::NoAnswer => Some(format!("No answer from the {service}.")),
        SourceState::Refused => Some(format!("The {service} refuses the request.")),
        SourceState::Busy => Some(format!("The {service} is busy.")),
        SourceState::UnreadableProxy => Some("The proxy setting cannot be read.".to_owned()),
    }
}

/// How much of its colour a picture has, when one of its pixels takes `points` points
/// of the screen: full up to the first of `limits`, gone at the second.
pub(crate) fn picture_alpha(points: f64, limits: (f64, f64)) -> f32 {
    let (full, gone) = (limits.0.log2(), limits.1.log2());
    (1.0 - (points.log2() - full) / (gone - full)).clamp(0.0, 1.0) as f32
}

/// The points of the view that one pixel of a picture of level `level` takes.
fn points_per_pixel(level: u8, camera: Camera, projection: &Projection) -> f64 {
    tiles::pixel_metres(camera.lat) / f64::from(1_u32 << level) / projection.metres_per_point()
}

/// The tiles of a layer that have a picture: the tile, the tile whose picture it shows,
/// and the texture of that picture.
pub(crate) type Found = Vec<(TileId, TileId, TextureId)>;

/// What one frame shows of one layer of pictures.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sheet {
    pub(crate) source: &'static Source,
    pub(crate) found: Found,
    /// Goes by the picture of the layer nearest to the middle.
    pub(crate) closer: Closer,
    /// How much of its colour the layer has, from 0 to 1.
    pub(crate) strength: f32,
}

/// What one frame shows of the pictures, the base first.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    pub(crate) layers: Vec<Sheet>,
    /// Each tile of the base has its own picture or a coarser one.
    pub(crate) covered: bool,
}

impl Shown {
    /// The strength of the base and whether it has no closer picture, when the base
    /// covers the view.
    pub(crate) fn cover(&self) -> Option<(f32, Closer)> {
        let base = self.layers.first().filter(|_| self.covered)?;
        Some((base.strength, base.closer))
    }
}

/// The tiles of one layer in the view.
struct Layer {
    source: &'static Source,
    level: u8,
    tiles: Vec<TileId>,
}

/// What a view asks of the services from one frame to the next.
#[derive(Default)]
pub(crate) struct Sheets {
    /// The lists of the tiles, made for `view`.
    layers: Vec<Layer>,
    view: Option<(Camera, Rect, f32)>,
    /// When the view last changed.
    moved_at: Option<Instant>,
    wished_at: Option<Instant>,
    wished_revision: u64,
    /// The lists were not asked for yet.
    pending: bool,
    /// Since when pictures of the base are awaited without a break.
    waiting_since: Option<Instant>,
    /// How often a list of tiles was made.
    #[cfg(test)]
    pub(crate) listings: usize,
}

impl Sheets {
    /// The work of one frame: takes the pictures that arrived, lists the tiles, asks for
    /// what is missing and says what there is to draw. The second value is the time
    /// after which a frame is wanted without any input.
    pub(crate) fn frame(
        &mut self,
        camera: Camera,
        projection: &Projection,
        ground: Ground,
        pictures: &mut Pictures,
        pixels_per_point: f32,
        now: Instant,
    ) -> (Shown, Option<Duration>) {
        pictures.begin_frame();
        self.list(camera, projection, ground, pixels_per_point, now);
        let mut layers: Vec<Sheet> = self
            .layers
            .iter()
            .map(|layer| {
                // Each shown tile asks for its picture in each frame, so that it stays.
                let found = layer.tiles.iter().filter_map(|&tile| {
                    let (picture, texture) = pictures.best(layer.source, tile)?;
                    Some((tile, picture, texture))
                });
                Sheet {
                    source: layer.source,
                    found: found.collect(),
                    closer: Closer::Absent,
                    strength: 0.0,
                }
            })
            .collect();
        let base = self.layers.first().zip(layers.first());
        let covered = base.is_some_and(|(layer, sheet)| {
            !layer.tiles.is_empty() && sheet.found.len() == layer.tiles.len()
        });
        let repaint = self.ask(ground, pictures, now);
        // After the asking, so that a wish of this frame counts as open.
        for (at, sheet) in layers.iter_mut().enumerate() {
            let Some(&(tile, picture, _)) = sheet.found.first() else {
                continue;
            };
            sheet.closer = self.closer(sheet.source, tile, picture, pictures, now);
            let limits = if at == 0 { BASE_POINTS } else { OVERLAY_POINTS };
            sheet.strength = match sheet.closer {
                Closer::Coming => 1.0,
                Closer::Absent | Closer::Held => {
                    let points = points_per_pixel(picture.z, camera, projection);
                    picture_alpha(points, limits)
                }
            };
        }
        (Shown { layers, covered }, repaint)
    }

    /// What is to be expected for `tile`, which shows `picture`.
    fn closer(
        &self,
        source: &'static Source,
        tile: TileId,
        picture: TileId,
        pictures: &Pictures,
        now: Instant,
    ) -> Closer {
        // Between a move and its wish nothing waits.
        let open =
            self.pending || pictures.revision() != self.wished_revision || pictures.waits(source);
        if picture == tile || pictures.no_finer(source, tile, picture) || !open {
            Closer::Absent
        } else if pictures.state(source, now) == SourceState::Working {
            Closer::Coming
        } else {
            Closer::Held
        }
    }

    /// Makes the lists of the tiles again when the view or the choice changed.
    fn list(
        &mut self,
        camera: Camera,
        projection: &Projection,
        ground: Ground,
        pixels_per_point: f32,
        now: Instant,
    ) {
        let view = (camera, projection.rect(), pixels_per_point);
        let same = self.view == Some(view);
        if !same && self.view.is_some() {
            self.moved_at = Some(now);
        }
        self.view = Some(view);
        let mut old = std::mem::take(&mut self.layers);
        for source in ground.layers() {
            let before = old.iter().position(|layer| layer.source == source);
            let before = before.map(|at| old.swap_remove(at));
            let layer = match before {
                Some(layer) if same => layer,
                before => {
                    let level = before.map(|layer| layer.level);
                    let (level, tiles) = tiles::view(projection, source, pixels_per_point, level);
                    self.pending = true;
                    #[cfg(test)]
                    {
                        self.listings += 1;
                    }
                    Layer {
                        source,
                        level,
                        tiles,
                    }
                }
            };
            self.layers.push(layer);
        }
        self.pending |= !old.is_empty();
    }

    /// Asks for the pictures of the lists: when the view rests, now and then while it
    /// moves, and at rest after each answer.
    fn ask(&mut self, ground: Ground, pictures: &mut Pictures, now: Instant) -> Option<Duration> {
        if ground.base == Base::World {
            pictures.stop_wishes();
            self.pending = false;
            return None;
        }
        let since = |at: Instant| now.saturating_duration_since(at);
        let still = self.moved_at.map_or(REST, since);
        let rested = still >= REST;
        // The lists or an answer since the last wish were not asked about yet.
        let open = self.pending || pictures.revision() != self.wished_revision;
        let wish = if rested {
            open
        } else {
            self.pending && self.wished_at.is_none_or(|at| since(at) >= MOVING_PERIOD)
        };
        if wish {
            let layers: Vec<(&Source, Vec<TileId>)> = self
                .layers
                .iter()
                .map(|layer| (layer.source, layer.tiles.clone()))
                .collect();
            pictures.wish(&layers, now);
            self.wished_at = Some(now);
            self.wished_revision = pictures.revision();
            self.pending = false;
        }
        (open && !rested && !wish).then(|| REST - still)
    }

    /// Another view is open: nothing more is asked for.
    pub(crate) fn leave(&mut self, pictures: &mut Pictures) {
        pictures.stop_wishes();
        self.pending = true;
        self.waiting_since = None;
    }

    /// The line about the base source, when there is something to say, and the time
    /// after which it may change. `drawn` says whether a picture of the service is in
    /// view.
    pub(crate) fn state_text(
        &mut self,
        ground: Ground,
        pictures: &Pictures,
        now: Instant,
        drawn: bool,
    ) -> (Option<String>, Option<Duration>) {
        let base = ground.base.source().filter(|base| pictures.waits(base));
        let Some(base) = base else {
            self.waiting_since = None;
            return (None, None);
        };
        let since = *self.waiting_since.get_or_insert(now);
        if let Some(failure) = failure_text(pictures.state(base, now), base.provider) {
            let rest = if drawn {
                ""
            } else {
                " The built-in map is shown."
            };
            return (Some(format!("{failure}{rest}")), None);
        }
        match LOADING_AFTER.checked_sub(now.saturating_duration_since(since)) {
            Some(left) if !left.is_zero() => (None, Some(left)),
            _ => (Some("Loading map".to_owned()), None),
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Vec2};

    use super::*;
    use crate::net::Answer;

    // One step on a resting view, and the answers to it come before the view rests again.
    #[test]
    fn an_answer_that_comes_before_the_rest_is_over_wants_a_frame_at_its_end() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let mut pictures = Pictures::offline();
        let mut sheets = Sheets::default();
        let mut frame = |lon: f64, pictures: &mut Pictures, now| {
            let camera = Camera {
                lat: 0.0,
                lon,
                width_m: 100_000.0,
            };
            let projection = Projection::new(camera, rect);
            sheets
                .frame(camera, &projection, Ground::default(), pictures, 1.0, now)
                .1
        };
        frame(0.0, &mut pictures, at(0));
        frame(0.1, &mut pictures, at(1_000));
        while pictures.serve(at(1_030), |_, _| Answer::Missing).is_some() {}
        let wanted = frame(0.1, &mut pictures, at(1_060));
        assert_eq!(wanted, Some(Duration::from_millis(90)));
        assert!(pictures.wishes().is_empty());
        frame(0.1, &mut pictures, at(1_150));
        assert!(!pictures.wishes().is_empty());
    }

    // The choice of each base, and names and roads that go with the satellite only.
    #[test]
    fn names_and_roads_go_over_the_satellite_pictures_only() {
        let names = |ground: Ground| {
            let layers = ground.layers().into_iter();
            layers.map(|source| source.name).collect::<Vec<_>>()
        };
        let mut ground = Ground::default();
        assert_eq!(names(ground), ["Satellite pictures", "Names and borders"]);
        ground.roads = true;
        assert_eq!(
            names(ground),
            ["Satellite pictures", "Roads", "Names and borders"]
        );
        for (base, expected) in [
            (Base::Streets, vec!["Streets"]),
            (Base::Topographic, vec!["Topographic"]),
            (Base::World, Vec::new()),
        ] {
            ground.base = base;
            assert_eq!(names(ground), expected);
        }
    }

    #[test]
    fn the_look_goes_by_the_choice() {
        for (base, theme, dark) in [
            (Base::Satellite, false, true),
            (Base::Streets, true, false),
            (Base::Topographic, true, false),
            (Base::World, true, true),
            (Base::World, false, false),
        ] {
            let ground = Ground {
                base,
                ..Ground::default()
            };
            assert_eq!(ground.dark(theme), dark, "{base:?} {theme}");
        }
    }

    // Full up to 16 points, gone at 64, and half way at 32 in the logarithm.
    #[test]
    fn a_picture_fades_when_it_is_far_larger_than_its_pixels() {
        for (points, alpha) in [(0.5, 1.0), (16.0, 1.0), (32.0, 0.5), (64.0, 0.0)] {
            assert!(
                (picture_alpha(points, BASE_POINTS) - alpha).abs() < 1e-6,
                "{points}"
            );
        }
        for (points, alpha) in [(4.0, 1.0), (8.0, 0.5), (16.0, 0.0)] {
            assert!(
                (picture_alpha(points, OVERLAY_POINTS) - alpha).abs() < 1e-6,
                "{points}"
            );
        }
    }
}
