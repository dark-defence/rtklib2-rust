//! The built-in world map: land, lakes, coasts, rivers and city names, and no country
//! borders. The file `assets/world.bin` lies in the program, so the map needs no internet.
//!
//! # Source
//!
//! Natural Earth, tag `v5.1.2` of `https://github.com/nvkelso/natural-earth-vector`
//! (commit `f1890d9f152c896d250a77557a5751a93d494776`), scale 1:50m. Its terms of use,
//! `https://www.naturalearthdata.com/about/terms-of-use/`: all versions of Natural Earth
//! raster and vector map data found on the website are in the public domain. The files of
//! the folders `50m_physical` and `50m_cultural`, with their SHA-256:
//!
//! * `ne_50m_land.shp`:
//!   `140d1419f7ace66bf0ea8ceb068cab544d413170f4e8c48e0a11bde6c978b319`
//! * `ne_50m_lakes.shp`:
//!   `0b94256e53f0a252dde49b9c57a7a1461454ac6e248c1fd02874d826dc469254`
//! * `ne_50m_rivers_lake_centerlines.shp`:
//!   `219c1817db97faef76ef239111556cfc3288e377336fa26eb463f9d78514a801`
//! * `ne_50m_populated_places_simple.shp`:
//!   `7905159f310ba6e803ea4a44fe1e279cab517b90ee199a265ad3e1a3ba3751b7`
//! * `ne_50m_populated_places_simple.dbf`:
//!   `73ffbcb50c46a7de88c136e928eb1169799d3d0c1ffe8e73d5cbc14f2b20e102`
//!
//! # Making the file
//!
//! With the five files in one folder, `RTKLIB2_WORLD_SOURCES=<folder> cargo test -p
//! rtklib2-gui -- --ignored world_map_` writes `world.bin` into that folder and compares
//! it with the file of the program. The SHA-256 of that file:
//! `6406256a5cff4b9695d88678d3753912c0b8fb7a771ceeee0a94b671cc22d710`.
//!
//! # The file
//!
//! The magic `RWM1`, the body, and the FNV-1a 64 bit check sum of the body,
//! little-endian. Numbers are varints: 7 bits a byte, the low group first; signed values
//! are zigzag coded. Places are in units of 1e-4 degrees, each as its difference to the
//! place before.
//!
//! The body holds two areas (land, lakes), the rivers and the cities. An area is a count
//! of blocks of 10 degrees; a block is its vertex count and places, its triangle count
//! and corners (each as the difference of the next new index to it), and its coast chain
//! count and chains (the first index, then the difference to the index before plus 1,
//! ended by 0). Places start at 0 in each block and river line. The rivers are a count of
//! lines, each a point count and places. The cities are a count, each a place, a scale
//! rank, a byte count and a UTF-8 name.

use std::sync::OnceLock;

use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

/// The units of a longitude or latitude in the file for one degree.
pub(crate) const UNITS_PER_DEGREE: f64 = 10_000.0;

/// Longitude 180 and latitude 90 degrees in units.
pub(crate) const EAST: i64 = 1_800_000;
pub(crate) const NORTH: i64 = 900_000;

/// The first bytes of the file.
pub(crate) const MAGIC: &[u8; 4] = b"RWM1";

/// Bytes of the check sum at the end of the file.
const SUM_BYTES: usize = 8;

/// The most points of one piece of a river.
const PIECE_POINTS: usize = 64;

/// The file of the program.
const ASSET: &[u8] = include_bytes!("../../assets/world.bin");

/// The check sum of the body of the file: FNV-1a of 64 bits (Fowler, Noll, Vo).
pub(crate) fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A place in units, `(longitude, latitude)`.
type Units = (i64, i64);

/// A block as the file holds it.
pub(crate) struct RawBlock {
    pub(crate) places: Vec<Units>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) chains: Vec<Vec<u32>>,
}

/// A city as the file holds it.
pub(crate) struct RawCity {
    pub(crate) place: Units,
    pub(crate) rank: u8,
    pub(crate) name: String,
}

/// The content of the file.
pub(crate) struct Raw {
    pub(crate) land: Vec<RawBlock>,
    pub(crate) lakes: Vec<RawBlock>,
    pub(crate) rivers: Vec<Vec<Units>>,
    pub(crate) cities: Vec<RawCity>,
}

/// What a damaged file gives.
const DAMAGED: &str = "the built-in map is damaged";

/// The rest of the body while it is read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], &'static str> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(DAMAGED)?;
        self.0 = rest;
        Ok(taken)
    }

    fn varint(&mut self) -> Result<u64, &'static str> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(DAMAGED)
    }

    /// A count of items: each takes a byte at least, so the rest of the body limits it.
    fn count(&mut self) -> Result<usize, &'static str> {
        let count = usize::try_from(self.varint()?).map_err(|_| DAMAGED)?;
        (count <= self.0.len()).then_some(count).ok_or(DAMAGED)
    }

    fn signed(&mut self) -> Result<i64, &'static str> {
        let value = self.varint()?;
        Ok((value >> 1) as i64 ^ -((value & 1) as i64))
    }

    /// The next place after `last`, which becomes the place. One unit outside longitude
    /// 180 and latitude 90 is allowed.
    fn place(&mut self, last: &mut Units) -> Result<Units, &'static str> {
        let x = last.0.checked_add(self.signed()?).ok_or(DAMAGED)?;
        let y = last.1.checked_add(self.signed()?).ok_or(DAMAGED)?;
        if x.unsigned_abs() > EAST as u64 + 1 || y.unsigned_abs() > NORTH as u64 + 1 {
            return Err(DAMAGED);
        }
        *last = (x, y);
        Ok(*last)
    }

    fn places(&mut self) -> Result<Vec<Units>, &'static str> {
        let count = self.count()?;
        let mut last = (0, 0);
        (0..count).map(|_| self.place(&mut last)).collect()
    }

    fn block(&mut self) -> Result<RawBlock, &'static str> {
        let places = self.places()?;
        let inside = |index: u64| {
            let below = index < places.len() as u64;
            below.then_some(index as u32).ok_or(DAMAGED)
        };
        let mut seen = 0u64;
        let mut triangles = Vec::new();
        for _ in 0..self.count()? {
            let mut triangle = [0; 3];
            for corner in &mut triangle {
                let back = self.varint()?;
                *corner = inside(seen.checked_sub(back).ok_or(DAMAGED)?)?;
                seen += u64::from(back == 0);
            }
            triangles.push(triangle);
        }
        let mut chains = Vec::new();
        for _ in 0..self.count()? {
            let mut index = i64::try_from(self.varint()?).map_err(|_| DAMAGED)?;
            let mut chain = vec![inside(index as u64)?];
            loop {
                let step = self.varint()?;
                if step == 0 {
                    break;
                }
                let step = step - 1;
                let step = (step >> 1) as i64 ^ -((step & 1) as i64);
                index = index.checked_add(step).ok_or(DAMAGED)?;
                chain.push(inside(u64::try_from(index).map_err(|_| DAMAGED)?)?);
            }
            chains.push(chain);
        }
        Ok(RawBlock {
            places,
            triangles,
            chains,
        })
    }

    fn area(&mut self) -> Result<Vec<RawBlock>, &'static str> {
        (0..self.count()?).map(|_| self.block()).collect()
    }

    fn city(&mut self, last: &mut Units) -> Result<RawCity, &'static str> {
        let place = self.place(last)?;
        let rank = self.take(1)?[0];
        let length = self.count()?;
        let name = std::str::from_utf8(self.take(length)?).map_err(|_| DAMAGED)?;
        Ok(RawCity {
            place,
            rank,
            name: name.to_owned(),
        })
    }
}

/// Reads the whole file. Damaged bytes give an error, never a panic.
pub(crate) fn decode(bytes: &[u8]) -> Result<Raw, &'static str> {
    let rest = bytes.strip_prefix(MAGIC).ok_or(DAMAGED)?;
    let (body, sum) = rest.split_last_chunk::<SUM_BYTES>().ok_or(DAMAGED)?;
    if checksum(body) != u64::from_le_bytes(*sum) {
        return Err(DAMAGED);
    }
    let mut reader = Reader(body);
    let land = reader.area()?;
    let lakes = reader.area()?;
    let rivers = (0..reader.count()?)
        .map(|_| reader.places())
        .collect::<Result<_, _>>()?;
    let mut last = (0, 0);
    let cities = (0..reader.count()?)
        .map(|_| reader.city(&mut last))
        .collect::<Result<_, _>>()?;
    if !reader.0.is_empty() {
        return Err(DAMAGED);
    }
    Ok(Raw {
        land,
        lakes,
        rivers,
        cities,
    })
}

/// A ball that holds a group of places, to skip the group when it can not be seen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ball {
    pub(crate) middle: [f64; 3],
    pub(crate) radius_m: f64,
}

impl Ball {
    /// The ball around the middle of `places`.
    pub(crate) fn around(places: impl Iterator<Item = [f64; 3]> + Clone) -> Ball {
        let count = places.clone().count().max(1) as f64;
        let sum = places.clone().fold([0.0; 3], |sum, p| {
            [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]]
        });
        let middle = sum.map(|v| v / count);
        let radius_m = places
            .map(|p| {
                let d = [0, 1, 2].map(|i| p[i] - middle[i]);
                (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
            })
            .fold(0.0, f64::max);
        Ball { middle, radius_m }
    }
}

/// A run of coast places of a block.
pub(crate) struct Chain {
    pub(crate) indices: Vec<u32>,
    pub(crate) ball: Ball,
}

/// One block of 10 degrees of an area, on the ellipsoid.
pub(crate) struct Block {
    /// ECEF places (m).
    pub(crate) places: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) coast: Vec<Chain>,
    pub(crate) ball: Ball,
}

/// A piece of a river.
pub(crate) struct Piece {
    pub(crate) places: Vec<[f64; 3]>,
    pub(crate) ball: Ball,
}

/// A city.
pub(crate) struct City {
    pub(crate) place: [f64; 3],
    pub(crate) rank: u8,
    pub(crate) name: String,
}

/// The world map on the ellipsoid.
pub(crate) struct World {
    pub(crate) land: Vec<Block>,
    pub(crate) lakes: Vec<Block>,
    pub(crate) rivers: Vec<Piece>,
    pub(crate) cities: Vec<City>,
}

/// The ECEF place on the ellipsoid of a place in units.
fn ecef((x, y): Units) -> [f64; 3] {
    let [lon, lat] = [x, y].map(|v| (v as f64 / UNITS_PER_DEGREE).to_radians());
    geodetic_to_ecef(&Geodetic::from_raw([lat, lon, 0.0])).into_array()
}

fn block(raw: RawBlock) -> Block {
    let places: Vec<[f64; 3]> = raw.places.into_iter().map(ecef).collect();
    let coast = raw
        .chains
        .into_iter()
        .map(|indices| Chain {
            ball: Ball::around(indices.iter().map(|&i| places[i as usize])),
            indices,
        })
        .collect();
    let ball = Ball::around(places.iter().copied());
    Block {
        places,
        triangles: raw.triangles,
        coast,
        ball,
    }
}

/// The pieces of a river line of at most [`PIECE_POINTS`] points; a piece starts at the
/// last point of the piece before.
fn pieces(line: &[Units]) -> impl Iterator<Item = Piece> + '_ {
    let step = PIECE_POINTS - 1;
    (0..line.len().saturating_sub(1))
        .step_by(step)
        .map(move |start| {
            let part = &line[start..line.len().min(start + PIECE_POINTS)];
            let places: Vec<[f64; 3]> = part.iter().copied().map(ecef).collect();
            let ball = Ball::around(places.iter().copied());
            Piece { places, ball }
        })
}

impl World {
    /// Reads the file and puts its places on the ellipsoid.
    pub(crate) fn read(bytes: &[u8]) -> Result<World, &'static str> {
        let raw = decode(bytes)?;
        Ok(World {
            land: raw.land.into_iter().map(block).collect(),
            lakes: raw.lakes.into_iter().map(block).collect(),
            rivers: raw.rivers.iter().flat_map(|line| pieces(line)).collect(),
            cities: raw
                .cities
                .into_iter()
                .map(|city| City {
                    place: ecef(city.place),
                    rank: city.rank,
                    name: city.name,
                })
                .collect(),
        })
    }
}

/// The map of the program, read once.
pub(crate) fn built_in() -> Result<&'static World, &'static str> {
    static WORLD: OnceLock<Result<World, &'static str>> = OnceLock::new();
    WORLD
        .get_or_init(|| World::read(ASSET))
        .as_ref()
        .map_err(|&e| e)
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::*;
    use crate::map::world_build::{cross, on_earth, put_area};

    /// The radius of the sphere with the area of the ellipsoid (km).
    const SPHERE_RADIUS_KM: f64 = 6_371.007_2;

    /// The largest file.
    const ASSET_BYTES_MAX: usize = 1_000_000;

    fn asset() -> Raw {
        decode(ASSET).expect("the file of the program")
    }

    /// The corners of the triangles of `blocks`.
    fn triangles(blocks: &[RawBlock]) -> impl Iterator<Item = [Units; 3]> + '_ {
        blocks.iter().flat_map(|block| {
            block
                .triangles
                .iter()
                .map(|t| t.map(|i| block.places[i as usize]))
        })
    }

    /// The area (km2) on the sphere of triangles whose edges are straight in longitude
    /// and latitude: minus the integral of sin(latitude) along their edges. A corner at
    /// the pole has no longitude of its own, so its two edges are meridians, with a step
    /// along the pole between them.
    fn area_km2(blocks: &[RawBlock]) -> f64 {
        let radians = |v: i64| (v as f64 / UNITS_PER_DEGREE).to_radians();
        let along = |a: Units, b: Units| {
            let (p, q) = (radians(a.1), radians(b.1));
            let across = radians(b.0) - radians(a.0);
            if a.1 == b.1 {
                across * p.sin()
            } else {
                across * (p.cos() - q.cos()) / (q - p)
            }
        };
        let mut sum = 0.0;
        for t in triangles(blocks) {
            let mut ring = Vec::new();
            for i in 0..3 {
                let corner = t[i];
                if corner.1 <= -NORTH {
                    ring.push((t[(i + 2) % 3].0, -NORTH));
                    ring.push((t[(i + 1) % 3].0, -NORTH));
                } else {
                    ring.push(corner);
                }
            }
            sum -= (0..ring.len())
                .map(|i| along(ring[i], ring[(i + 1) % ring.len()]))
                .sum::<f64>();
        }
        sum * SPHERE_RADIUS_KM * SPHERE_RADIUS_KM
    }

    // The areas of the rings of the source files on the same sphere, equal rings once:
    // computed by a separate Python script from the source files.
    #[test]
    fn the_areas_are_those_of_the_source() {
        let raw = asset();
        for (blocks, expected, bound) in [
            (&raw.land, 146_631_266.6, 1e-6),
            (&raw.lakes, 1_033_206.1, 1e-5),
        ] {
            let area = area_km2(blocks);
            assert!((area / expected - 1.0).abs() < bound, "{area} {expected}");
        }
    }

    // Each edge of a triangle is shared with a neighbour, or it is coast. This is what
    // leaves no crack between two cells.
    #[test]
    fn every_edge_has_a_reverse_edge_or_is_coast() {
        let raw = asset();
        for blocks in [&raw.land, &raw.lakes] {
            let mut edges = std::collections::HashMap::new();
            for t in triangles(blocks) {
                let t = t.map(on_earth);
                for edge in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *edges.entry(edge).or_insert(0) += 1;
                }
            }
            let mut coast = std::collections::HashSet::new();
            for block in blocks {
                for chain in &block.chains {
                    for pair in chain.windows(2) {
                        let [a, b] = [pair[0], pair[1]].map(|i| on_earth(block.places[i as usize]));
                        coast.insert((a, b));
                    }
                }
            }
            for (&(a, b), &count) in &edges {
                assert_eq!(count, 1, "an edge is used twice: {a:?} {b:?}");
                let shared = edges.contains_key(&(b, a));
                assert!(shared != coast.contains(&(a, b)), "{a:?} {b:?}");
            }
            assert!(coast.iter().all(|edge| edges.contains_key(edge)));
        }
    }

    // A triangle lies in one cell of 2.5 degrees and turns left.
    #[test]
    fn every_triangle_is_small_and_has_an_area() {
        let raw = asset();
        for blocks in [&raw.land, &raw.lakes] {
            for t in triangles(blocks) {
                for of in [|p: Units| p.0, |p: Units| p.1] {
                    let values = t.map(of);
                    let span = values.iter().max().unwrap() - values.iter().min().unwrap();
                    assert!(span <= 25_000, "{t:?}");
                }
                assert!(cross(t[0], t[1], t[2]) > 0, "{t:?}");
            }
        }
    }

    /// Whether the place lies in a triangle of `blocks`.
    fn holds(blocks: &[RawBlock], latitude: f64, longitude: f64) -> bool {
        let p = [longitude, latitude].map(|v| (v * UNITS_PER_DEGREE).round() as i64);
        let p = (p[0], p[1]);
        triangles(blocks).any(|t| (0..3).all(|i| cross(t[i], t[(i + 1) % 3], p) >= 0))
    }

    // The same Python script tests these places against the source files.
    #[test]
    fn land_and_water_are_where_the_source_has_them() {
        let raw = asset();
        for (lat, lon) in [
            (0.0, 20.0),
            (-89.5, 0.0),
            (67.5, 179.9),
            (67.5, -179.9),
            (72.0, -40.0),
        ] {
            assert!(holds(&raw.land, lat, lon), "land: {lat} {lon}");
        }
        for (lat, lon) in [
            (0.0, -30.0),
            (89.5, 0.0),
            (42.0, 51.0),
            (-10.0, -20.0),
            (-30.0, 179.95),
        ] {
            assert!(!holds(&raw.land, lat, lon), "no land: {lat} {lon}");
        }
        for (lat, lon) in [(-1.0, 33.0), (47.7, -87.5)] {
            assert!(holds(&raw.lakes, lat, lon), "lake: {lat} {lon}");
        }
    }

    // The source has 186 places of a scale rank up to 2.
    #[test]
    fn the_cities_have_names_that_the_font_can_draw() {
        let raw = asset();
        assert_eq!(raw.cities.len(), 186);
        assert!(raw.cities.iter().any(|city| city.name == "Kyiv"));
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        let font = egui::FontId::proportional(12.0);
        for city in &raw.cities {
            assert!(city.rank <= 2, "{}", city.name);
            assert!(!city.name.contains(['(', '[']), "{}", city.name);
            let drawn = ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, &city.name));
            assert!(drawn, "{}", city.name);
        }
    }

    #[test]
    fn the_file_is_small_and_reads() {
        assert!(ASSET.len() <= ASSET_BYTES_MAX, "{}", ASSET.len());
        let world = built_in().expect("a world map");
        assert!(!world.land.is_empty() && !world.lakes.is_empty() && !world.rivers.is_empty());
        for piece in &world.rivers {
            assert!(piece.places.len() <= PIECE_POINTS && piece.places.len() > 1);
        }
        let counts = |blocks: &[Block]| {
            let triangles: usize = blocks.iter().map(|b| b.triangles.len()).sum();
            let places: usize = blocks.iter().map(|b| b.places.len()).sum();
            (blocks.len(), triangles, places)
        };
        println!(
            "{} bytes; land {:?}, lakes {:?}; cities {}",
            ASSET.len(),
            counts(&world.land),
            counts(&world.lakes),
            world.cities.len()
        );
    }

    /// A file with the body `body` and its check sum.
    fn file(body: &[u8]) -> Vec<u8> {
        [&MAGIC[..], body, &checksum(body).to_le_bytes()].concat()
    }

    #[test]
    fn damaged_bytes_give_an_error() {
        for i in 0..20 {
            let cut = &ASSET[..ASSET.len() * i / 20];
            assert!(decode(cut).is_err(), "{i}");
        }
        let mut magic = ASSET.to_vec();
        magic[0] = b'X';
        assert!(decode(&magic).is_err());
        let mut sum = ASSET.to_vec();
        *sum.last_mut().expect("not empty") ^= 1;
        assert!(decode(&sum).is_err());
        // A file with no block, river and city reads; the same with more bytes, with a
        // count above the rest of the body, or with a number that does not end does not.
        assert!(decode(&file(&[0, 0, 0, 0])).is_ok());
        assert!(decode(&file(&[0, 0, 0, 0, 0])).is_err());
        assert!(decode(&file(&[0, 0, 100, 0])).is_err());
        assert!(decode(&file(&[255; 12])).is_err());
        // One block of one triangle with its three places; then the last corner points
        // to a fourth place, and then a chain does.
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert((0, 0), vec![[(1, 1), (100, 1), (1, 100)]]);
        let mut body = Vec::new();
        put_area(&mut body, &blocks);
        body.extend([0, 0, 0]);
        assert!(decode(&file(&body)).is_ok());
        let block = |corners: &[u8], chains: &[u8]| {
            let places = [3, 2, 2, 198, 1, 0, 197, 1, 198, 1];
            let mut body = vec![1];
            body.extend(places);
            body.extend(corners);
            body.extend(chains);
            body.extend([0, 0, 0]);
            file(&body)
        };
        assert!(decode(&block(&[1, 0, 0, 0], &[0])).is_ok());
        assert!(decode(&block(&[1, 0, 0, 3], &[0])).is_err());
        assert!(decode(&block(&[2, 0, 0, 0, 0, 0, 0], &[0])).is_err());
        assert!(decode(&block(&[1, 0, 0, 0], &[1, 3, 0])).is_err());
        assert!(World::read(&[]).is_err());
    }
}
