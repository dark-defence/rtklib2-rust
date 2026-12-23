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
