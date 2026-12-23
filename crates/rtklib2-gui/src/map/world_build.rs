//! Makes the built-in world map from its source files. It is test code: the program holds
//! the result, the sources never go into the repository.
//!
//! Land and lakes are cut into cells of 2.5 degrees and each cell into triangles. Every
//! cut is made once, in whole units, so both sides of a cut hold the same places: no crack
//! can open between two cells, and nothing is split while the map is drawn. The coast is
//! every edge that no other triangle shares.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::world::{MAGIC, UNITS_PER_DEGREE, checksum};

/// A place in units of the file, `(longitude, latitude)`.
pub(super) type P = (i64, i64);

/// An edge of a ring, from one place to the next, with the land on its left.
type Edge = (P, P);

/// The triangles of each block of 10 degrees.
pub(super) type Blocks = BTreeMap<(i64, i64), Vec<[P; 3]>>;

/// The side of a cell and of a block in units: 2.5 and 10 degrees.
const CELL: i64 = 25_000;
const CELLS_PER_BLOCK: i64 = 4;

/// Longitude 180 and latitude 90 degrees in units.
pub(super) const EAST: i64 = 1_800_000;
pub(super) const NORTH: i64 = 900_000;

/// A source place this near to longitude 180, or to a pole, goes one unit outside. The
/// source ends at latitude -89.99893.
const EAST_SNAP: i64 = 10;
const NORTH_SNAP: i64 = 20;

/// The cities up to this scale rank go into the map.
const CITY_RANK_MAX: u8 = 2;

/// The variable that names the folder of the source files.
const SOURCES_VARIABLE: &str = "RTKLIB2_WORLD_SOURCES";

/// The source files of Natural Earth v5.1.2, each with its length and its check sum
/// (see [`checksum`]).
const SOURCE_FILES: [(&str, usize, u64); 5] = [
    ("ne_50m_land.shp", 1_050_332, 0xf911_5498_e56e_419e),
    ("ne_50m_lakes.shp", 339_832, 0x5e82_1a89_b0d6_3fea),
    (
        "ne_50m_rivers_lake_centerlines.shp",
        440_568,
        0x3589_bfaa_36c5_69b6,
    ),
    (
        "ne_50m_populated_places_simple.shp",
        35_128,
        0xc689_d6d4_e2bc_d645,
    ),
    (
        "ne_50m_populated_places_simple.dbf",
        1_900_044,
        0x6f81_9af7_5fe8_ffb8,
    ),
];

/// Bytes of the file header of a shapefile.
const SHP_HEADER_BYTES: usize = 100;

/// Bytes of the header of a shapefile record: number and length in 16 bit words, both
/// big-endian.
const SHP_RECORD_HEADER_BYTES: usize = 8;

/// Shape types of a shapefile record (ESRI Shapefile Technical Description, 1998).
const SHAPE_NULL: u32 = 0;
const SHAPE_POINT: u32 = 1;
const SHAPE_POLYLINE: u32 = 3;
const SHAPE_POLYGON: u32 = 5;

/// Bytes of the header of a DBF file before its field descriptors, and of one of them.
const DBF_HEADER_BYTES: usize = 32;
const DBF_FIELD_BYTES: usize = 32;

/// The byte that ends the field descriptors of a DBF file.
const DBF_FIELDS_END: u8 = 0x0D;

/// Bytes of the name of a DBF field, and the place of its length.
const DBF_NAME_BYTES: usize = 11;
const DBF_LENGTH_AT: usize = 16;

/// The bytes `at..at + N` of `bytes`.
fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    bytes[at..at + N].try_into().expect("the length is N")
}

fn le32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes_at(bytes, at)) as usize
}

fn double(bytes: &[u8], at: usize) -> [f64; 2] {
    [at, at + 8].map(|at| f64::from_le_bytes(bytes_at(bytes, at)))
}

/// The parts of every record of a shapefile, in file order, each part as places
/// `[longitude, latitude]`. A point record is one part of one place; a null record has no
/// part.
fn shp_records(bytes: &[u8]) -> Vec<Vec<Vec<[f64; 2]>>> {
    let mut records = Vec::new();
    let mut at = SHP_HEADER_BYTES;
    while at < bytes.len() {
        let length = u32::from_be_bytes(bytes_at(bytes, at + 4)) as usize * 2;
        let record = at + SHP_RECORD_HEADER_BYTES;
        let kind = le32(bytes, record) as u32;
        let parts = match kind {
            SHAPE_NULL => Vec::new(),
            SHAPE_POINT => vec![vec![double(bytes, record + 4)]],
            SHAPE_POLYLINE | SHAPE_POLYGON => {
                // The box of 32 bytes, then the counts of parts and points, then the
                // first point of each part.
                let (count, points) = (le32(bytes, record + 36), le32(bytes, record + 40));
                let first = |k: usize| {
                    if k < count {
                        le32(bytes, record + 44 + 4 * k)
                    } else {
                        points
                    }
                };
                let base = record + 44 + 4 * count;
                (0..count)
                    .map(|k| {
                        (first(k)..first(k + 1))
                            .map(|j| double(bytes, base + 16 * j))
                            .collect()
                    })
                    .collect()
            }
            other => panic!("unknown shape type {other}"),
        };
        records.push(parts);
        at = record + length;
    }
    records
}

/// The values of the `fields` of every record of a DBF file, as trimmed texts.
fn dbf_rows(bytes: &[u8], fields: &[&str]) -> Vec<Vec<String>> {
    let records = le32(bytes, 4);
    let header = usize::from(u16::from_le_bytes(bytes_at(bytes, 8)));
    let length = usize::from(u16::from_le_bytes(bytes_at(bytes, 10)));
    // The place and length of each field in a record; a record starts with a delete mark.
    let mut places = Vec::new();
    let mut offset = 1;
    for descriptor in bytes[DBF_HEADER_BYTES..header].chunks(DBF_FIELD_BYTES) {
        if descriptor[0] == DBF_FIELDS_END {
            break;
        }
        let name = &descriptor[..DBF_NAME_BYTES];
        let name = name.split(|&b| b == 0).next().expect("one part at least");
        let width = usize::from(descriptor[DBF_LENGTH_AT]);
        places.push((String::from_utf8_lossy(name).into_owned(), offset, width));
        offset += width;
    }
    let at = |field: &str| {
        let place = places.iter().find(|(name, _, _)| name == field);
        let (_, offset, width) = place.unwrap_or_else(|| panic!("no field {field}"));
        (*offset, *width)
    };
    (0..records)
        .map(|i| {
            let record = &bytes[header + i * length..][..length];
            fields
                .iter()
                .map(|field| {
                    let (offset, width) = at(field);
                    let text = String::from_utf8(record[offset..offset + width].to_vec());
                    text.expect("UTF-8").trim_matches([' ', '\0']).to_owned()
                })
                .collect()
        })
        .collect()
}

/// Twice the area of a triangle, above 0 when `a`, `b`, `c` turn left.
pub(super) fn cross(a: P, b: P, c: P) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// The edges of a ring of places.
fn edges(ring: &[P]) -> impl Iterator<Item = Edge> + '_ {
    (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()]))
}

/// Twice the signed area of a ring, above 0 when the ring turns left.
fn area2(ring: &[P]) -> i64 {
    edges(ring).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum()
}

/// A source place in units. A place near longitude 180 or near a pole goes one unit
/// outside; a place on a line of the grid moves one unit off it, so that no vertex is
/// ever on a line.
fn snap(place: [f64; 2]) -> P {
    let [mut x, mut y] = place.map(|v| (v * UNITS_PER_DEGREE).round() as i64);
    if x.abs() >= EAST - EAST_SNAP {
        x = x.signum() * (EAST + 1);
    } else if x % CELL == 0 {
        x += 1;
    }
    if y.abs() >= NORTH - NORTH_SNAP {
        y = y.signum() * (NORTH + 1);
    } else if y % CELL == 0 {
        y += 1;
    }
    (x, y)
}

/// The rings of polygon records in units, with the land on the left. The source holds
/// outer rings clockwise and holes the other way, so each ring is turned. A ring that
/// repeats an earlier ring is dropped.
pub(super) fn rings(records: &[Vec<Vec<[f64; 2]>>]) -> Vec<Vec<P>> {
    let mut seen = HashSet::new();
    let mut rings = Vec::new();
    for part in records.iter().flatten() {
        let mut ring: Vec<P> = part.iter().map(|&place| snap(place)).collect();
        ring.dedup();
        while ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        ring.reverse();
        if ring.len() > 2 && seen.insert(ring.clone()) {
            rings.push(ring);
        }
    }
    rings
}

/// The places at longitude 180 east take the latitude of the nearest place at 180 west,
/// so that both sides of that line hold the same places.
fn join_date_line(rings: &mut [Vec<P>]) {
    let west: Vec<i64> = rings
        .iter()
        .flatten()
        .filter(|p| p.0 == -EAST - 1)
        .map(|p| p.1)
        .collect();
    for place in rings.iter_mut().flatten().filter(|p| p.0 == EAST + 1) {
        if let Some(&near) = west.iter().min_by_key(|&&y| (y - place.1).abs()) {
            place.1 = near;
        }
    }
}

/// The lines of the grid between the coordinates `a` and `b`.
fn lines_between(a: i64, b: i64) -> std::ops::RangeInclusive<i64> {
    let (low, high) = (a.min(b), a.max(b));
    low.div_euclid(CELL) + 1..=high.div_euclid(CELL)
}

/// The other coordinate where the edge from `(a, u)` to `(b, v)` crosses the line `c`.
fn crossing(a: i64, b: i64, c: i64, u: i64, v: i64) -> f64 {
    u as f64 + (v - u) as f64 * ((c - a) as f64 / (b - a) as f64)
}

/// The crossings of rings with one line of the grid: the place on the line and the
/// direction of the edge.
type Crossings = BTreeMap<i64, Vec<(f64, i64)>>;

/// The stretches of one line of the grid that lie in land, cut at the crossing lines and
/// limited to `limit`.
fn land_stretches(crossings: &mut [(f64, i64)], limit: i64) -> Result<Vec<P>, String> {
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut stretches = Vec::new();
    let mut winding = 0;
    for pair in crossings.windows(2) {
        winding += pair[0].1;
        let [mut low, high] =
            [pair[0].0, pair[1].0].map(|v| (v.round() as i64).clamp(-limit, limit));
        if winding < 0 && low != high {
            return Err(format!("winding {winding} between {low} and {high}"));
        }
        while low < high {
            let next = ((low.div_euclid(CELL) + 1) * CELL).min(high);
            for _ in 0..winding {
                stretches.push((low, next));
            }
            low = next;
        }
    }
    if crossings.iter().map(|c| c.1).sum::<i64>() != 0 {
        return Err("a line of the grid is open".to_owned());
    }
    Ok(stretches)
}

/// The edges of the land inside each cell: the rings cut at every line of the grid, and
/// the stretches of the lines that lie in land, once for the cell on each side.
fn cut(rings: &[Vec<P>]) -> Result<BTreeMap<P, Vec<Edge>>, String> {
    let mut cells: BTreeMap<P, Vec<Edge>> = BTreeMap::new();
    let (mut upright, mut level) = (Crossings::new(), Crossings::new());
    for (a, b) in rings.iter().flat_map(|ring| edges(ring)) {
        let mut cuts = vec![(0.0, a), (1.0, b)];
        for k in lines_between(a.0, b.0) {
            let line = k * CELL;
            // At longitude 180 both sides take the place of the source.
            let y = if line.abs() == EAST {
                (if a.0.abs() > EAST { a.1 } else { b.1 }) as f64
            } else {
                crossing(a.0, b.0, line, a.1, b.1)
            };
            if line.abs() <= EAST {
                upright
                    .entry(k)
                    .or_default()
                    .push((y, (b.0 - a.0).signum()));
            }
            cuts.push((
                (line - a.0) as f64 / (b.0 - a.0) as f64,
                (line, y.round() as i64),
            ));
        }
        for k in lines_between(a.1, b.1) {
            let line = k * CELL;
            let x = crossing(a.1, b.1, line, a.0, b.0);
            if line.abs() <= NORTH {
                level.entry(k).or_default().push((x, (a.1 - b.1).signum()));
            }
            cuts.push((
                (line - a.1) as f64 / (b.1 - a.1) as f64,
                (x.round() as i64, line),
            ));
        }
        cuts.sort_by(|p, q| p.0.total_cmp(&q.0));
        for pair in cuts.windows(2) {
            let (from, to) = (pair[0].1, pair[1].1);
            if from == to {
                continue;
            }
            let t = (pair[0].0 + pair[1].0) / 2.0;
            let x = a.0 as f64 + (b.0 - a.0) as f64 * t;
            let y = a.1 as f64 + (b.1 - a.1) as f64 * t;
            if x.abs() > EAST as f64 || y.abs() > NORTH as f64 {
                continue;
            }
            let cell = [x, y].map(|v| (v / CELL as f64).floor() as i64);
            cells
                .entry((cell[0], cell[1]))
                .or_default()
                .push((from, to));
        }
    }
    for (&k, crossings) in &mut upright {
        let line = k * CELL;
        for (low, high) in land_stretches(crossings, NORTH)? {
            let row = low.div_euclid(CELL);
            if line > -EAST {
                cells
                    .entry((k - 1, row))
                    .or_default()
                    .push(((line, low), (line, high)));
            }
            if line < EAST {
                cells
                    .entry((k, row))
                    .or_default()
                    .push(((line, high), (line, low)));
            }
        }
    }
    for (&k, crossings) in &mut level {
        let line = k * CELL;
        for (low, high) in land_stretches(crossings, EAST)? {
            let column = low.div_euclid(CELL);
            if line > -NORTH {
                cells
                    .entry((column, k - 1))
                    .or_default()
                    .push(((high, line), (low, line)));
            }
            if line < NORTH {
                cells
                    .entry((column, k))
                    .or_default()
                    .push(((low, line), (high, line)));
            }
        }
    }
    Ok(cells)
}

/// The rings that directed edges form. An edge and its reverse cancel. At a fork the
/// sharpest turn is taken; a ring that touches itself is cut there.
fn loops(cell: &[Edge]) -> Result<Vec<Vec<P>>, String> {
    let mut count: HashMap<Edge, i32> = HashMap::new();
    for edge in cell {
        *count.entry(*edge).or_default() += 1;
    }
    let mut next: BTreeMap<P, Vec<P>> = BTreeMap::new();
    let mut left = 0;
    for (&(a, b), &n) in &count {
        for _ in 0..n - count.get(&(b, a)).copied().unwrap_or(0) {
            next.entry(a).or_default().push(b);
            left += 1;
        }
    }
    for places in next.values_mut() {
        places.sort_unstable();
    }
    let mut rings = Vec::new();
    while left > 0 {
        let start = next
            .iter()
            .find(|(_, to)| !to.is_empty())
            .map(|(&from, _)| from);
        let start = start.ok_or("an edge without a start")?;
        let mut path = vec![start];
        let mut at_index = HashMap::from([(start, 0)]);
        let mut from: Option<P> = None;
        let mut at = start;
        loop {
            let to = next.get_mut(&at).filter(|to| !to.is_empty());
            let to = to.ok_or_else(|| format!("open ring at {at:?}"))?;
            let pick = match from {
                None => 0,
                Some(from) => sharpest(at, from, to),
            };
            let place = to.swap_remove(pick);
            to.sort_unstable();
            left -= 1;
            // A vertex that comes again closes a ring of its own.
            if let Some(&k) = at_index.get(&place) {
                let ring: Vec<P> = path.drain(k..).collect();
                for p in &ring {
                    at_index.remove(p);
                }
                if ring.len() > 2 {
                    rings.push(ring);
                }
                let Some(&last) = path.last() else {
                    break;
                };
                from = Some(last);
                at_index.insert(place, path.len());
                path.push(place);
                at = place;
                continue;
            }
            at_index.insert(place, path.len());
            path.push(place);
            from = Some(at);
            at = place;
        }
    }
    Ok(rings)
}

/// The index in `to` of the edge from `at` that turns sharpest after the edge from
/// `from`.
fn sharpest(at: P, from: P, to: &[P]) -> usize {
    let angle = |p: P| ((p.1 - at.1) as f64).atan2((p.0 - at.0) as f64);
    let turn = |p: P| {
        let turn = (angle(from) - angle(p)).rem_euclid(std::f64::consts::TAU);
        // Straight back is the last choice.
        if turn == 0.0 { f64::INFINITY } else { turn }
    };
    let best = (0..to.len()).min_by(|&i, &j| turn(to[i]).total_cmp(&turn(to[j])));
    best.expect("one edge at least")
}

/// Whether `p` lies inside `ring`.
fn inside(ring: &[P], p: P) -> bool {
    edges(ring)
        .filter(|(a, b)| (a.1 > p.1) != (b.1 > p.1) && (cross(*a, *b, p) > 0) == (b.1 > a.1))
        .count()
        % 2
        == 1
}

/// Whether the segments `a b` and `c d` meet at more than a shared end.
fn meets(a: P, b: P, c: P, d: P) -> bool {
    if a == c || a == d || b == c || b == d {
        return cross(a, b, c) == 0 && cross(a, b, d) == 0;
    }
    let side = |p, q, r| cross(p, q, r).signum();
    side(a, b, c) * side(a, b, d) <= 0 && side(c, d, a) * side(c, d, b) <= 0
}

/// One ring of `outer` with its `holes`, each joined by the shortest free bridge.
fn join(mut outer: Vec<P>, mut holes: Vec<Vec<P>>) -> Result<Vec<P>, String> {
    while !holes.is_empty() {
        let mut pairs: Vec<(i64, usize, usize, usize)> = Vec::new();
        for (h, hole) in holes.iter().enumerate() {
            for (i, a) in outer.iter().enumerate() {
                for (j, b) in hole.iter().enumerate() {
                    pairs.push(((a.0 - b.0).pow(2) + (a.1 - b.1).pow(2), h, i, j));
                }
            }
        }
        pairs.sort_unstable();
        let free = |a: P, b: P| {
            std::iter::once(&outer)
                .chain(&holes)
                .all(|ring| edges(ring).all(|(c, d)| !meets(a, b, c, d)))
        };
        let bridge = pairs
            .iter()
            .find(|&&(_, h, i, j)| free(outer[i], holes[h][j]));
        let &(_, h, i, j) = bridge.ok_or("no free bridge to a hole")?;
        let hole = holes.swap_remove(h);
        let mut ring = outer[..=i].to_vec();
        ring.extend(hole[j..].iter().chain(&hole[..=j]));
        ring.extend(&outer[i..]);
        outer = ring;
    }
    Ok(outer)
}

/// The triangles of a ring by cutting ears, with the exact test in whole units.
fn ears(mut ring: Vec<P>) -> Result<Vec<[P; 3]>, String> {
    let mut triangles = Vec::new();
    while ring.len() > 3 {
        let n = ring.len();
        let corner = |i: usize| [ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]];
        let ear = (0..n).find(|&i| {
            let [a, b, c] = corner(i);
            cross(a, b, c) > 0
                && ring.iter().all(|&v| {
                    v == a
                        || v == b
                        || v == c
                        || !(cross(a, b, v) >= 0 && cross(b, c, v) >= 0 && cross(c, a, v) >= 0)
                })
        });
        // Without an ear a vertex on a straight line goes, with a flat triangle.
        let straight = || {
            (0..n).find(|&i| {
                let [a, b, c] = corner(i);
                cross(a, b, c) == 0
            })
        };
        let i = ear
            .or_else(straight)
            .ok_or_else(|| format!("no ear, {n} places left"))?;
        triangles.push(corner(i));
        ring.remove(i);
    }
    triangles.push([ring[0], ring[1], ring[2]]);
    Ok(triangles)
}

/// The place on the Earth of a place of the file: longitude 180 is -180 and the south
/// pole is one point.
pub(super) fn on_earth(p: P) -> P {
    if p.1 <= -NORTH {
        (0, -NORTH)
    } else if p.0 == EAST {
        (-EAST, p.1)
    } else {
        p
    }
}

/// The triangles of the areas of `rings`, by block.
pub(super) fn triangles(mut rings: Vec<Vec<P>>) -> Result<Blocks, String> {
    join_date_line(&mut rings);
    let mut blocks = Blocks::new();
    for (cell, sides) in cut(&rings)? {
        let in_cell = |e: String| format!("cell {cell:?}: {e}");
        let (mut outer, holes): (Vec<_>, Vec<_>) = loops(&sides)
            .map_err(in_cell)?
            .into_iter()
            .filter(|ring| area2(ring) != 0)
            .partition(|ring| area2(ring) > 0);
        outer.sort_by_key(|ring| area2(ring));
        let mut own: Vec<Vec<Vec<P>>> = vec![Vec::new(); outer.len()];
        for hole in holes {
            let of = outer
                .iter()
                .position(|o| hole.iter().any(|p| !o.contains(p) && inside(o, *p)));
            own[of.ok_or_else(|| in_cell("a hole without land".to_owned()))?].push(hole);
        }
        let block = (
            cell.0.div_euclid(CELLS_PER_BLOCK),
            cell.1.div_euclid(CELLS_PER_BLOCK),
        );
        let list = blocks.entry(block).or_default();
        for (ring, holes) in outer.into_iter().zip(own) {
            list.extend(ears(join(ring, holes).map_err(in_cell)?).map_err(in_cell)?);
        }
    }
    // A triangle that is flat at the pole goes away.
    for list in blocks.values_mut() {
        list.retain(|t| {
            let [a, b, c] = t.map(on_earth);
            a != b && b != c && c != a
        });
    }
    blocks.retain(|_, list| !list.is_empty());
    Ok(blocks)
}

/// The edges of the triangles that have no reverse edge on the Earth: the coast.
pub(super) fn coast(blocks: &Blocks) -> HashSet<Edge> {
    let mut count: HashMap<Edge, i32> = HashMap::new();
    for triangle in blocks.values().flatten() {
        for (a, b) in edges(&triangle.map(on_earth)) {
            *count.entry((a, b)).or_default() += 1;
        }
    }
    let reverse = |(a, b): Edge| count.get(&(b, a)).copied().unwrap_or(0);
    count
        .iter()
        .filter(|&(&edge, &n)| n > reverse(edge))
        .map(|(&edge, _)| edge)
        .collect()
}

/// Appends `value` in groups of 7 bits, the low group first.
fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value > 127 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

/// A signed value as an unsigned one with small values for small sizes.
fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

/// Appends a place as its difference to `last`, which becomes the place.
fn put_place(out: &mut Vec<u8>, last: &mut P, place: P) {
    varint(out, zigzag(place.0 - last.0));
    varint(out, zigzag(place.1 - last.1));
    *last = place;
}

/// Appends one area: its blocks, each with its vertices, triangles and coast chains.
pub(super) fn put_area(out: &mut Vec<u8>, blocks: &Blocks) {
    let coast = coast(blocks);
    varint(out, blocks.len() as u64);
    for list in blocks.values() {
        let mut index: HashMap<P, i64> = HashMap::new();
        let mut places = Vec::new();
        let mut corners = Vec::new();
        for &place in list.iter().flatten() {
            let next = places.len() as i64;
            let i = *index.entry(place).or_insert_with(|| {
                places.push(place);
                next
            });
            varint(&mut corners, (next - i) as u64);
        }
        varint(out, places.len() as u64);
        let mut last = (0, 0);
        for &place in &places {
            put_place(out, &mut last, place);
        }
        varint(out, list.len() as u64);
        out.extend(corners);
        put_chains(out, list, &coast, &index);
    }
}

/// Appends the coast edges of a block as chains of vertex indices.
fn put_chains(out: &mut Vec<u8>, list: &[[P; 3]], coast: &HashSet<Edge>, index: &HashMap<P, i64>) {
    let mut next: BTreeMap<P, Vec<P>> = BTreeMap::new();
    for (a, b) in list.iter().flat_map(|t| edges(t)) {
        if coast.contains(&(on_earth(a), on_earth(b))) {
            next.entry(a).or_default().push(b);
        }
    }
    let into: HashSet<P> = next.values().flatten().copied().collect();
    let mut chains = Vec::new();
    let mut count = 0u64;
    // An open chain starts at a place that no edge leads to.
    while let Some(start) = next
        .iter()
        .filter(|(_, to)| !to.is_empty())
        .map(|(&from, _)| from)
        .min_by_key(|from| into.contains(from))
    {
        let mut at = start;
        let mut current = index[&at];
        varint(&mut chains, current as u64);
        count += 1;
        while let Some(place) = next.get_mut(&at).and_then(Vec::pop) {
            let i = index[&place];
            varint(&mut chains, zigzag(i - current) + 1);
            current = i;
            at = place;
        }
        chains.push(0);
    }
    varint(out, count);
    out.extend(chains);
}

/// Appends the river lines.
fn put_rivers(out: &mut Vec<u8>, records: &[Vec<Vec<[f64; 2]>>]) {
    let lines: Vec<Vec<P>> = records
        .iter()
        .flatten()
        .map(|part| {
            let mut line: Vec<P> = part
                .iter()
                .map(|place| {
                    let [x, y] = place.map(|v| (v * UNITS_PER_DEGREE).round() as i64);
                    (x, y)
                })
                .collect();
            line.dedup();
            line
        })
        .collect();
    varint(out, lines.len() as u64);
    for line in lines {
        varint(out, line.len() as u64);
        let mut last = (0, 0);
        for place in line {
            put_place(out, &mut last, place);
        }
    }
}

/// Appends the cities up to scale rank [`CITY_RANK_MAX`], in the order of the file. The
/// name has its runs of white space made one space; no other field is read.
fn put_cities(out: &mut Vec<u8>, points: &[Vec<Vec<[f64; 2]>>], rows: &[Vec<String>]) {
    let cities: Vec<(P, u8, String)> = points
        .iter()
        .zip(rows)
        .filter_map(|(point, row)| {
            let rank: u8 = row[1].parse().expect("a scale rank");
            let [x, y] = point[0][0].map(|v| (v * UNITS_PER_DEGREE).round() as i64);
            let name = row[0].split_whitespace().collect::<Vec<_>>().join(" ");
            (rank <= CITY_RANK_MAX).then_some(((x, y), rank, name))
        })
        .collect();
    varint(out, cities.len() as u64);
    let mut last = (0, 0);
    for (place, rank, name) in cities {
        put_place(out, &mut last, place);
        out.push(rank);
        varint(out, name.len() as u64);
        out.extend(name.as_bytes());
    }
}

/// The bytes of the five source files.
pub(super) struct Sources {
    pub(super) land: Vec<u8>,
    pub(super) lakes: Vec<u8>,
    pub(super) rivers: Vec<u8>,
    pub(super) cities: Vec<u8>,
    pub(super) city_table: Vec<u8>,
}

/// The file of the world map: the magic, the body and its check sum.
pub(super) fn build(sources: &Sources) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    for area in [&sources.land, &sources.lakes] {
        put_area(&mut body, &triangles(rings(&shp_records(area)))?);
    }
    put_rivers(&mut body, &shp_records(&sources.rivers));
    let rows = dbf_rows(&sources.city_table, &["name", "scalerank"]);
    put_cities(&mut body, &shp_records(&sources.cities), &rows);
    let sum = checksum(&body);
    Ok([&MAGIC[..], &body, &sum.to_le_bytes()].concat())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// Reads the five source files from `folder` and checks each.
    fn read_sources(folder: &Path) -> Sources {
        let mut files = SOURCE_FILES.iter().map(|&(name, length, sum)| {
            let path = folder.join(name);
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(bytes.len(), length, "{name}: another length");
            assert_eq!(checksum(&bytes), sum, "{name}: another content");
            bytes
        });
        let mut next = || files.next().expect("five files");
        Sources {
            land: next(),
            lakes: next(),
            rivers: next(),
            cities: next(),
            city_table: next(),
        }
    }

    // Writes the map into the folder of the sources, never into the repository, and then
    // compares it with the file that the program holds.
    #[test]
    #[ignore = "makes the built-in world map"]
    fn world_map_from_its_sources() {
        let folder = std::env::var_os(SOURCES_VARIABLE).expect("RTKLIB2_WORLD_SOURCES");
        let folder = Path::new(&folder);
        let map = build(&read_sources(folder)).expect("a world map");
        let made = folder.join("world.bin");
        std::fs::write(&made, &map).expect("write the map");
        let asset = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/world.bin");
        let held = std::fs::read(&asset).unwrap_or_default();
        assert!(
            held == map,
            "the map differs from {}: copy {} there when the change is wanted",
            asset.display(),
            made.display()
        );
    }

    /// A shapefile of the records `contents`.
    fn shp(contents: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = vec![0; SHP_HEADER_BYTES];
        for (number, content) in (1u32..).zip(contents) {
            bytes.extend(number.to_be_bytes());
            bytes.extend((content.len() as u32 / 2).to_be_bytes());
            bytes.extend(content);
        }
        bytes
    }

    fn point_bytes(places: &[[f64; 2]]) -> Vec<u8> {
        places
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect()
    }

    // Layout of the records as ESRI Shapefile Technical Description, 1998, gives it.
    #[test]
    fn points_lines_and_empty_records_are_read() {
        let point = [
            SHAPE_POINT.to_le_bytes().to_vec(),
            point_bytes(&[[1.0, 2.0]]),
        ]
        .concat();
        let line = [
            SHAPE_POLYLINE.to_le_bytes().to_vec(),
            vec![0; 32],
            2u32.to_le_bytes().to_vec(),
            3u32.to_le_bytes().to_vec(),
            0u32.to_le_bytes().to_vec(),
            2u32.to_le_bytes().to_vec(),
            point_bytes(&[[0.0, 0.0], [1.0, 0.0], [5.0, 6.0]]),
        ]
        .concat();
        let records = shp_records(&shp(&[point, SHAPE_NULL.to_le_bytes().to_vec(), line]));
        assert_eq!(records[0], vec![vec![[1.0, 2.0]]]);
        assert!(records[1].is_empty());
        assert_eq!(
            records[2],
            vec![vec![[0.0, 0.0], [1.0, 0.0]], vec![[5.0, 6.0]]]
        );
    }

    #[test]
    fn fields_of_a_table_are_read_by_name() {
        let field = |name: &str, width: u8| {
            let mut bytes = vec![0; DBF_FIELD_BYTES];
            bytes[..name.len()].copy_from_slice(name.as_bytes());
            bytes[DBF_LENGTH_AT] = width;
            bytes
        };
        let mut table = vec![0; DBF_HEADER_BYTES];
        table[4..8].copy_from_slice(&2u32.to_le_bytes());
        let header = DBF_HEADER_BYTES + 2 * DBF_FIELD_BYTES + 1;
        table[8..10].copy_from_slice(&(header as u16).to_le_bytes());
        table[10..12].copy_from_slice(&9u16.to_le_bytes());
        table.extend(field("name", 6));
        table.extend(field("rank", 2));
        table.push(DBF_FIELDS_END);
        table.extend(" Oslo   1".as_bytes());
        table.extend("*Bern  12".as_bytes());
        let rows = dbf_rows(&table, &["rank", "name"]);
        assert_eq!(rows, [["1", "Oslo"], ["12", "Bern"]]);
    }

    /// The area of the triangles in the plane, in square units, and the number of edges
    /// that have no reverse edge. No edge may be used twice in one direction.
    fn measure(blocks: &Blocks) -> (i64, usize) {
        let area: i64 = blocks
            .values()
            .flatten()
            .map(|t| cross(t[0], t[1], t[2]))
            .sum();
        let mut used = HashSet::new();
        for t in blocks.values().flatten() {
            let t = t.map(on_earth);
            for edge in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                assert!(used.insert(edge), "edge used twice: {edge:?}");
            }
        }
        assert!(
            blocks
                .values()
                .flatten()
                .all(|t| cross(t[0], t[1], t[2]) > 0)
        );
        (area / 2, coast(blocks).len())
    }

    /// The rings of one polygon record; the rings run clockwise for land, as in the
    /// source.
    fn area_of(parts: &[&[[f64; 2]]]) -> Blocks {
        let record = parts.iter().map(|p| p.to_vec()).collect();
        triangles(rings(&[record])).expect("triangles")
    }

    const SQUARE: [[f64; 2]; 4] = [[1.0, 1.0], [1.0, 4.0], [4.0, 4.0], [4.0, 1.0]];

    // A square of 3 by 3 degrees over the corner of four cells: 9e8 square units. Each
    // of its four sides is cut once, so 8 edges are coast.
    #[test]
    fn a_square_over_four_cells_has_its_area_and_a_closed_coast() {
        let (area, edges) = measure(&area_of(&[&SQUARE]));
        assert_eq!(area, 900_000_000);
        assert_eq!(edges, 8);
    }

    // A hole of 1 by 1 degree, turned the other way, takes 1e8 square units; its sides
    // are coast too.
    #[test]
    fn a_hole_is_left_out() {
        let hole = [[2.0, 2.0], [3.0, 2.0], [3.0, 3.0], [2.0, 3.0]];
        let (area, edges) = measure(&area_of(&[&SQUARE, &hole]));
        assert_eq!(area, 800_000_000);
        assert_eq!(edges, 12 + 4);
    }

    #[test]
    fn a_ring_that_repeats_is_dropped() {
        let (area, _) = measure(&area_of(&[&SQUARE, &SQUARE]));
        assert_eq!(area, 900_000_000);
    }

    // The source cuts an area at longitude 180 into two parts. Both sides join: of the
    // two parts of 1 by 1 degree no edge at 180 is coast.
    #[test]
    fn no_coast_runs_along_longitude_180() {
        let east = [[179.0, 1.0], [179.0, 2.0], [180.0, 2.0], [180.0, 1.0]];
        let west = [[-180.0, 1.0], [-180.0, 2.0], [-179.0, 2.0], [-179.0, 1.0]];
        let blocks = area_of(&[&east, &west]);
        let (area, edges) = measure(&blocks);
        assert_eq!(area, 200_000_000);
        assert_eq!(edges, 6);
        assert!(
            coast(&blocks)
                .iter()
                .all(|(a, b)| a.0 != -EAST || b.0 != -EAST)
        );
    }

    // A cap from latitude -88 to the south pole: its only coast is the line at -88: one
    // edge in each of the 144 cells around the Earth, and one more because the source
    // has a place at longitude 0, one unit beside the line there.
    #[test]
    fn a_cap_at_the_south_pole_has_no_edge_at_the_pole() {
        let cap = [
            [-180.0, -90.0],
            [-180.0, -88.0],
            [0.0, -88.0],
            [180.0, -88.0],
            [180.0, -90.0],
            [0.0, -90.0],
        ];
        let blocks = area_of(&[&cap]);
        let (_, edges) = measure(&blocks);
        assert_eq!(edges, 145);
        assert!(
            coast(&blocks)
                .iter()
                .all(|(a, b)| a.1 == -880_000 && b.1 == -880_000)
        );
    }
}
