//! The map services that give pictures of the Earth, and the address of one picture.
//!
//! A service cuts the world in squares (tiles) after Web Mercator (EPSG method 1024):
//! level `z` has `2^z` columns and rows. An address names the row before the column.

use std::hash::{Hash, Hasher};

/// One tile of a level: column `x` from the date line to the east, row `y` from the north.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TileId {
    pub(crate) z: u8,
    pub(crate) x: u32,
    pub(crate) y: u32,
}

impl TileId {
    /// The tile of the level above that holds this one. The one tile of level 0 has none.
    pub(crate) fn parent(self) -> Option<TileId> {
        Some(TileId {
            z: self.z.checked_sub(1)?,
            x: self.x / 2,
            y: self.y / 2,
        })
    }
}

/// What a picture holds, which sets how many of its pixels a screen needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Detail {
    /// Only a picture: one pixel for each screen pixel.
    Pixels,
    /// It has letters, which must stay large enough to read.
    Text,
}

/// One map service. Two sources are the same source when they have the same address.
#[derive(Debug)]
pub(crate) struct Source {
    pub(crate) name: &'static str,
    pub(crate) service: &'static str,
    pub(crate) provider: &'static str,
    /// The address of a picture, with `{z}`, `{y}` and `{x}`.
    pub(crate) address: &'static str,
    pub(crate) level_max: u8,
    /// The text that the service asks to show with its map.
    pub(crate) attribution: &'static str,
    pub(crate) detail: Detail,
    /// The map looks dark, so ink on it is light.
    pub(crate) dark: bool,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.address == other.address
    }
}

impl Eq for Source {}

impl Hash for Source {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.address.hash(state);
    }
}

impl Source {
    /// The address of the picture of `tile`.
    pub(crate) fn address_of(&self, tile: TileId) -> String {
        self.address
            .replace("{z}", &tile.z.to_string())
            .replace("{y}", &tile.y.to_string())
            .replace("{x}", &tile.x.to_string())
    }
}

/// The address of a service of Esri. A tile that it does not have gives status 404 and
/// no grey picture, as `blankTile=false` asks.
macro_rules! esri {
    ($path:literal) => {
        concat!(
            "https://services.arcgisonline.com/ArcGIS/rest/services/",
            $path,
            "/MapServer/tile/{z}/{y}/{x}?blankTile=false"
        )
    };
}

/// The finest level of the services of Esri.
const ESRI_LEVEL_MAX: u8 = 23;

// The attribution texts are the `copyrightText` of each service, letter by letter.

pub(crate) static SATELLITE: Source = Source {
    name: "Satellite pictures",
    service: "Esri World Imagery",
    provider: "Esri",
    address: esri!("World_Imagery"),
    level_max: ESRI_LEVEL_MAX,
    attribution: "Source: Esri, Vantor, Earthstar Geographics, and the GIS User Community",
    detail: Detail::Pixels,
    dark: true,
};

pub(crate) static NAMES: Source = Source {
    name: "Names and borders",
    service: "Esri World Boundaries and Places",
    provider: "Esri",
    address: esri!("Reference/World_Boundaries_and_Places"),
    level_max: ESRI_LEVEL_MAX,
    attribution: "Esri, HERE, Garmin, (c) OpenStreetMap contributors, and the GIS user community",
    detail: Detail::Text,
    dark: true,
};

pub(crate) static ROADS: Source = Source {
    name: "Roads",
    service: "Esri World Transportation",
    provider: "Esri",
    address: esri!("Reference/World_Transportation"),
    level_max: ESRI_LEVEL_MAX,
    attribution: "Esri, HERE, Garmin, (c) OpenStreetMap contributors",
    detail: Detail::Text,
    dark: true,
};

pub(crate) static STREETS: Source = Source {
    name: "Streets",
    service: "Esri World Street Map",
    provider: "Esri",
    address: esri!("World_Street_Map"),
    level_max: ESRI_LEVEL_MAX,
    attribution: "Sources: Esri, HERE, Garmin, USGS, Intermap, INCREMENT P, NRCan, Esri Japan, \
                  METI, Esri China (Hong Kong), Esri Korea, Esri (Thailand), NGCC, (c) \
                  OpenStreetMap contributors, and the GIS User Community",
    detail: Detail::Text,
    dark: false,
};

pub(crate) static TOPOGRAPHIC: Source = Source {
    name: "Topographic",
    service: "Esri World Topographic Map",
    provider: "Esri",
    address: esri!("World_Topo_Map"),
    level_max: ESRI_LEVEL_MAX,
    attribution: "Sources: Esri, HERE, Garmin, Intermap, increment P Corp., GEBCO, USGS, FAO, \
                  NPS, NRCAN, GeoBase, IGN, Kadaster NL, Ordnance Survey, Esri Japan, METI, Esri \
                  China (Hong Kong), (c) OpenStreetMap contributors, and the GIS User Community",
    detail: Detail::Text,
    dark: false,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_source_of_esri_asks_for_row_before_column_and_no_blank_tile() {
        for source in [&SATELLITE, &NAMES, &ROADS, &STREETS, &TOPOGRAPHIC] {
            let address = source.address;
            assert!(address.starts_with("https://services.arcgisonline.com/"));
            assert!(address.ends_with("blankTile=false"));
            let places = ["{z}", "{y}", "{x}"].map(|part| {
                assert_eq!(address.matches(part).count(), 1, "{address}");
                address.find(part)
            });
            assert!(places.is_sorted(), "{address}");
            assert_eq!((source.provider, source.level_max), ("Esri", 23));
            assert!(source.service.starts_with("Esri World "));
        }
    }

    // The picture at this address shows the Trocadero in Paris, so row and column are in
    // their places.
    #[test]
    fn a_tile_of_paris_has_its_address() {
        let paris = TileId {
            z: 15,
            x: 16592,
            y: 11272,
        };
        assert_eq!(
            SATELLITE.address_of(paris),
            "https://services.arcgisonline.com/ArcGIS/rest/services/World_Imagery\
             /MapServer/tile/15/11272/16592?blankTile=false"
        );
    }

    // Each attribution is the text that the service gives, and it decides what is shown.
    #[test]
    fn the_sources_have_their_names_texts_and_looks() {
        let table = [
            (
                &SATELLITE,
                "Satellite pictures",
                Detail::Pixels,
                true,
                "Source: Esri, Vantor",
            ),
            (
                &NAMES,
                "Names and borders",
                Detail::Text,
                true,
                "Esri, HERE, Garmin",
            ),
            (&ROADS, "Roads", Detail::Text, true, "Esri, HERE, Garmin"),
            (
                &STREETS,
                "Streets",
                Detail::Text,
                false,
                "Sources: Esri, HERE, Garmin, USGS",
            ),
            (
                &TOPOGRAPHIC,
                "Topographic",
                Detail::Text,
                false,
                "Sources: Esri, HERE",
            ),
        ];
        for (source, name, detail, dark, start) in table {
            assert_eq!(
                (source.name, source.detail, source.dark),
                (name, detail, dark)
            );
            assert!(source.attribution.starts_with(start), "{name}");
        }
        // The lengths in bytes of the texts as the services give them.
        let lengths = [&SATELLITE, &NAMES, &ROADS, &STREETS, &TOPOGRAPHIC]
            .map(|source| source.attribution.len());
        assert_eq!(lengths, [71, 78, 50, 200, 232]);
    }

    #[test]
    fn the_parent_of_a_tile_holds_it() {
        let tile = TileId { z: 2, x: 3, y: 1 };
        let parent = tile.parent();
        assert_eq!(parent, Some(TileId { z: 1, x: 1, y: 0 }));
        assert_eq!(
            parent.and_then(TileId::parent),
            Some(TileId { z: 0, x: 0, y: 0 })
        );
        assert_eq!(TileId { z: 0, x: 0, y: 0 }.parent(), None);
    }

    #[test]
    fn sources_are_the_same_by_their_address() {
        let copy = Source {
            name: "other name",
            ..SATELLITE
        };
        assert!(copy == SATELLITE && NAMES != SATELLITE);
    }
}
