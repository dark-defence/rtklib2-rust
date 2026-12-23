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

#[cfg(test)]
mod tests {
    use super::*;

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
        let made = |name, address| Source {
            name,
            service: "",
            provider: "",
            address,
            level_max: 0,
            attribution: "",
            detail: Detail::Pixels,
            dark: false,
        };
        let first = made("first", "http://127.0.0.1:1/{z}/{y}/{x}");
        let other = made("other", "http://127.0.0.1:2/{z}/{y}/{x}");
        assert!(first == made("copy", first.address) && first != other);
        let tile = TileId { z: 3, x: 2, y: 1 };
        assert_eq!(first.address_of(tile), "http://127.0.0.1:1/3/1/2");
        let text = Source {
            detail: Detail::Text,
            ..made("letters", first.address)
        };
        assert_eq!(
            (text.name, text.service, text.provider),
            ("letters", "", "")
        );
        assert_eq!((text.level_max, text.attribution), (0, ""));
        assert_eq!((text.detail, text.dark), (Detail::Text, false));
    }
}
