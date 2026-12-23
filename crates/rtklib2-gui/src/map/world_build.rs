//! Makes the built-in world map from its source files. It is test code: the program holds
//! the result, the sources never go into the repository.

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
