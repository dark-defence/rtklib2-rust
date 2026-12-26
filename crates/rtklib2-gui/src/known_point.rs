//! The point that the user knows, to which the distances of the tracks are told: its
//! place, where it comes from, and the reading of its fields. It is kept in memory only
//! and goes into no status, log, file or `Debug`.

use std::fmt;
use std::sync::Arc;

use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};

use crate::series::origin::TypedPlace;

#[cfg(test)]
mod tests;

/// The names of the fields of a point: latitude, longitude and height.
pub(crate) const FIELD_NAMES: [&str; 3] = ["Latitude (deg)", "Longitude (deg)", "Height (m)"];

/// The smallest and the largest value of each field.
const LIMITS: [(f64, f64); 3] = [(-90.0, 90.0), (-180.0, 180.0), (-10_000.0, 100_000.0)];

/// The decimals of the fields that the program fills: under a millimetre on the ground.
const PLACE_DECIMALS: [usize; 3] = [9, 9, 3];

/// The place of the field of the height, which may stay empty.
const HEIGHT: usize = 2;

/// The name of a point that has none of its own.
pub(crate) const LABEL: &str = "Known point";

/// Where a point comes from.
#[derive(Clone, PartialEq)]
pub(crate) enum Source {
    Typed,
    Picked,
    /// A place of a KML file, with its name when it has one.
    Place(Option<Arc<str>>),
    /// The base station of the file of this name.
    Base(String),
}

/// It says the kind of the source, and no name of a place or a file.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Source::Typed => "Typed",
            Source::Picked => "Picked",
            Source::Place(_) => "Place",
            Source::Base(_) => "Base",
        })
    }
}

/// The known point: its place and where it comes from.
#[derive(Clone, PartialEq)]
pub(crate) struct KnownPoint {
    pub(crate) place: TypedPlace,
    pub(crate) source: Source,
}

/// It says where the point comes from, and no number of it.
impl fmt::Debug for KnownPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownPoint")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl KnownPoint {
    /// A point at the position `ecef` (m) with no height, from `source`.
    pub(crate) fn on_ground(ecef: [f64; 3], source: Source) -> KnownPoint {
        let place = ecef_to_geodetic(&EcefPosition::from_raw(ecef));
        KnownPoint {
            place: TypedPlace {
                latitude_deg: place.latitude_rad().to_degrees(),
                longitude_deg: place.longitude_rad().to_degrees(),
                height_m: None,
            },
            source,
        }
    }

    /// The base station at `ecef` (m) of the file `name`.
    pub(crate) fn base_of(ecef: &EcefPosition, name: &str) -> KnownPoint {
        let place = ecef_to_geodetic(ecef);
        KnownPoint {
            place: TypedPlace {
                latitude_deg: place.latitude_rad().to_degrees(),
                longitude_deg: place.longitude_rad().to_degrees(),
                height_m: Some(place.height_m()),
            },
            source: Source::Base(name.to_owned()),
        }
    }

    /// The name of the point on the map.
    pub(crate) fn label(&self) -> &str {
        match &self.source {
            Source::Place(Some(name)) => name,
            _ => LABEL,
        }
    }

    /// What is said of a point that was not typed.
    pub(crate) fn source_text(&self) -> Option<String> {
        match &self.source {
            Source::Picked => Some("Picked on the map: can be metres off.".to_owned()),
            Source::Base(name) => Some(format!(
                "Base station of {name}, not the place of the rover."
            )),
            Source::Typed | Source::Place(_) => None,
        }
    }

    /// The point of the ellipsoid under it (ECEF, m), where the map draws it.
    pub(crate) fn ground(&self) -> [f64; 3] {
        let place = Geodetic::from_raw([
            self.place.latitude_deg.to_radians(),
            self.place.longitude_deg.to_radians(),
            0.0,
        ]);
        geodetic_to_ecef(&place).into_array()
    }
}

/// The number in `text`, when it is one in the range of field `field`.
pub(crate) fn number(text: &str, field: usize) -> Option<f64> {
    let (low, high) = LIMITS[field];
    let value: f64 = text.trim().parse().ok()?;
    (low..=high).contains(&value).then_some(value)
}

/// What is wrong with field `field` of the texts, when something is: an empty height is
/// not wrong.
pub(crate) fn wrong(texts: &[String; 3], field: usize) -> Option<String> {
    let text = &texts[field];
    if number(text, field).is_some() || (field == HEIGHT && text.trim().is_empty()) {
        return None;
    }
    let (name, (low, high)) = (FIELD_NAMES[field], LIMITS[field]);
    Some(format!("{name}: a number from {low} to {high}."))
}

/// The place that the fields hold; `None` when one of them is wrong.
pub(crate) fn read(texts: &[String; 3]) -> Option<TypedPlace> {
    if (0..texts.len()).any(|field| wrong(texts, field).is_some()) {
        return None;
    }
    Some(TypedPlace {
        latitude_deg: number(&texts[0], 0)?,
        longitude_deg: number(&texts[1], 1)?,
        height_m: number(&texts[HEIGHT], HEIGHT),
    })
}

/// The texts of the fields that show `place`.
pub(crate) fn texts(place: &TypedPlace) -> [String; 3] {
    let values = [
        Some(place.latitude_deg),
        Some(place.longitude_deg),
        place.height_m,
    ];
    std::array::from_fn(|i| {
        values[i].map_or_else(String::new, |v| format!("{:.*}", PLACE_DECIMALS[i], v))
    })
}
