//! The ground map: what the user chose and the map services that go with the choice.

use super::source::{NAMES, ROADS, SATELLITE, STREETS, Source, TOPOGRAPHIC};

/// The heading of the choice in the left panel.
pub(crate) const HEADING: &str = "Ground map";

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
}
