//! The replay of an input file by its time tag file (`::T`): the read side of C
//! `openfile_` and `readfile` (`src/stream.c` lines 602-605, 628-654 and 841-883). A
//! read gives the bytes of the data file up to the position of the first record whose
//! tick is above the target tick, `(tick - tick of the open) * speed + start * 1000` in
//! ms (compared as C does, with the wrap of 32 bits), and sets the clock to the time of
//! that record. Known differences from C: KD-S9, KD-S10, KD-S11, KD-S13 and KD-S14 in
//! the [module documentation of `stream`](crate::stream).

use std::fs::File;
use std::io::{self, ErrorKind, Read};

use rtklib2_formats::timetag::{ENCODED_HEADER_LEN, TagHeader, decode_header};

/// Reads the header of a time tag file from `reader`: at most 76 bytes, then the decode
/// (C `openfile_`, `src/stream.c` lines 641-651). A header that is short or bad gives
/// an error of kind `InvalidData` (KD-S11).
fn read_header(reader: &mut impl Read) -> io::Result<TagHeader> {
    let mut bytes = Vec::with_capacity(ENCODED_HEADER_LEN);
    reader
        .take(ENCODED_HEADER_LEN as u64)
        .read_to_end(&mut bytes)?;
    decode_header(&bytes).map_err(|error| io::Error::new(ErrorKind::InvalidData, error.to_string()))
}

/// Opens the time tag file `tag_name` and reads its header (see `read_header`).
pub(crate) fn read_tag_header(tag_name: &str) -> io::Result<TagHeader> {
    read_header(&mut File::open(tag_name)?)
}
