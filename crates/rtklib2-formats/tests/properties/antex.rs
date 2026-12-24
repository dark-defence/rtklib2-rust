//! Antenna files: both readers on any bytes.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_formats::antex::{AntennaFile, read_antex, read_ngs};
use std::cell::Cell;

/// Pieces of antenna files, so that the made-up input reaches more than the first
/// check of a line.
const PIECES: [&str; 20] = [
    "                                                            START OF ANTENNA\n",
    "                                                            END OF ANTENNA\n",
    "A               NONE012                                     TYPE / SERIAL NO\n",
    "A               NONEG01                                     TYPE / SERIAL NO\n",
    "   G01                                                      START OF FREQUENCY\n",
    "   G05                                                      START OF FREQUENCY\n",
    "                                                            END OF FREQUENCY\n",
    "      1.00      2.00      3.00                              NORTH / EAST / UP\n",
    "      1.00     1e400       nan                              NORTH / EAST / UP\n",
    "   NOAZI    0.00   -0.25   -0.97   -2.08   -3.46   -4.95   -6.38   -7.57\n",
    "     0.0    90.0     2.5                                    ZEN1 / ZEN2 / DZEN\n",
    "NAME    NONE\n",
    " 1.0 2.0 3.0\n",
    " 1 2 3 4 5 6 7 8 9 10\n",
    " 1 2 3 4 5 6 7 8 9\n",
    " ",
    "\n",
    "\r",
    "|",
    "1e999",
];

fn part() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..24),
        12 => prop::sample::select(&PIECES[..]).prop_map(|piece| piece.as_bytes().to_vec()),
    ]
}

fn is_sound(file: &AntennaFile) -> bool {
    file.antennas.iter().all(|antenna| {
        antenna.phase_centers.iter().all(|center| {
            center.slot < 3
                && center.offset.as_array().iter().all(|v| v.is_finite())
                && center.variation.iter().all(|v| v.is_finite())
        })
    })
}

#[test]
fn any_bytes_give_finite_values_in_known_slots() {
    let antennas = Cell::new(0_usize);
    check(
        512,
        0x616e_7465,
        prop::collection::vec(part(), 0..48),
        |parts| {
            let bytes = parts.concat();
            for read in [read_antex, read_ngs] {
                let file =
                    read(bytes.as_slice()).map_err(|e| TestCaseError::fail(e.to_string()))?;
                prop_assert!(is_sound(&file));
                antennas.set(antennas.get() + file.antennas.len());
            }
            Ok(())
        },
    );
    // Some of the made-up files hold an antenna.
    assert!(antennas.get() > 0);
}
