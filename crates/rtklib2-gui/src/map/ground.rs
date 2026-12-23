//! The ground map: what the user chose, which pictures of map services the view Map
//! shows for it, when they are asked for, and the texts that go with them.

use std::time::{Duration, Instant};

use eframe::egui::{Rect, TextureId};
use rtklib2_core::consts::RE_WGS84;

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

/// The points that a pixel of a picture takes, up to which the picture has its full
/// colour, and from which nothing is left of it (start values, `untested`). Between the
/// two its colour goes by the logarithm of the points.
const FULL_POINTS_PER_PIXEL: f64 = 16.0;
const GONE_POINTS_PER_PIXEL: f64 = 64.0;

/// The width and height of the picture of a tile (pixels).
const TILE_PIXELS: f64 = 256.0;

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

/// How much of its colour a base picture has, when one of its pixels takes `points`
/// points of the screen.
pub(crate) fn picture_alpha(points: f64) -> f32 {
    let (full, gone) = (FULL_POINTS_PER_PIXEL.log2(), GONE_POINTS_PER_PIXEL.log2());
    (1.0 - (points.log2() - full) / (gone - full)).clamp(0.0, 1.0) as f32
}

/// The tiles of a layer that have a picture: the tile, the tile whose picture it shows,
/// and the texture of that picture.
pub(crate) type Found = Vec<(TileId, TileId, TextureId)>;

/// What one frame shows of the pictures.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shown {
    pub(crate) layers: Vec<(&'static Source, Found)>,
    /// Each tile of the base has its own picture or a coarser one.
    pub(crate) covered: bool,
}

impl Shown {
    /// The points of the view that one pixel of the base picture nearest to the middle
    /// takes, when the base has a picture.
    pub(crate) fn enlargement(&self, camera: Camera, projection: &Projection) -> Option<f64> {
        let (_, picture, _) = self.layers.first()?.1.first()?;
        // Pictures end near 85 degrees.
        let lat = camera.lat.abs().min(85f64.to_radians());
        let pixels = TILE_PIXELS * f64::from(1_u32 << picture.z);
        let pixel_m = std::f64::consts::TAU * RE_WGS84 * lat.cos() / pixels;
        Some(pixel_m / projection.metres_per_point())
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
        let layers: Vec<(&Source, Found)> = self
            .layers
            .iter()
            .map(|layer| {
                // Each shown tile asks for its picture in each frame, so that it stays.
                let found = layer.tiles.iter().filter_map(|&tile| {
                    let (picture, texture) = pictures.best(layer.source, tile)?;
                    Some((tile, picture, texture))
                });
                (layer.source, found.collect())
            })
            .collect();
        let base = self.layers.first().zip(layers.first());
        let covered = base.is_some_and(|(layer, (_, found))| {
            !layer.tiles.is_empty() && found.len() == layer.tiles.len()
        });
        let repaint = self.ask(ground, pictures, now);
        (Shown { layers, covered }, repaint)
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
        let wish = if rested {
            self.pending || pictures.revision() != self.wished_revision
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
        (self.pending && !rested).then(|| REST - still)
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
    use super::*;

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
            assert!((picture_alpha(points) - alpha).abs() < 1e-6, "{points}");
        }
    }
}
