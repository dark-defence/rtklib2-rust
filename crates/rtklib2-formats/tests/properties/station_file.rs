//! Station position files: the reader on any bytes.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_formats::station::find_station;
use std::cell::Cell;

/// Pieces of station lists and SINEX files, so that the made-up input reaches more than
/// the first check of a line.
const PIECES: [&str; 14] = [
    "35.0 139.0 10.0 BASE\n",
    "95 -1e308 1e308 BASE\n",
    "1e999 nan 0 BASE\n",
    "1 2 3 BASE1234 % 4 5 6\n",
    "%=SNX 2.02\n",
    "+SOLUTION/ESTIMATE\n",
    "-SOLUTION/ESTIMATE\n",
    "     1 STAX   BASE  A    1 26:300:00000 m    2  1.500000000000000E+00 .001       \n",
    "     2 STAY   BASE  A    1 26:300:00000 m    2  9.999999999999999D+999 .001      \n",
    "     2 STAY   BASE  A    1 26:300:00000 m    2 -2.500000000000000E+00 .001       \n",
    "     3 STAZ   BASE  A    1 26:300:00000 m    2  3.000000000000000E+00 .001       \n",
    "* a comment\n",
    "%",
    "\r\n",
];

fn part() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..24),
        12 => prop::sample::select(&PIECES[..]).prop_map(|piece| piece.as_bytes().to_vec()),
    ]
}

#[test]
fn any_bytes_give_finite_positions() {
    let (lists, sinex) = (Cell::new(0_usize), Cell::new(0_usize));
    check(
        512,
        0x7374_6170,
        prop::collection::vec(part(), 0..24),
        |parts| {
            let bytes = parts.concat();
            for name in ["BASE", "BASE1234", ""] {
                let found = find_station(bytes.as_slice(), name)
                    .map_err(|e| TestCaseError::fail(e.to_string()))?;
                if let Some(position) = found {
                    prop_assert!(position.into_array().iter().all(|v| v.is_finite()));
                    let count = match bytes.windows(5).any(|w| w == b"%=SNX") {
                        true => &sinex,
                        false => &lists,
                    };
                    count.set(count.get() + 1);
                }
            }
            Ok(())
        },
    );
    // Some of the made-up files of each form hold the station.
    assert!(lists.get() > 0 && sinex.get() > 0);
}
