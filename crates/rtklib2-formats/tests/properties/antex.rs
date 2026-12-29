//! Antenna files: both readers on any bytes.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_formats::antex::{AntennaFile, read_antex, read_ngs};
use std::cell::Cell;

/// A whole entry of an NGS file with its own name: offset (north, east, up) and
/// variation of L1 and of L2, in mm.
const WHOLE_NGS_ENTRY: &str = "WHOLE   NONE
 1.0 2.0 3.0
 1 2 3 4 5 6 7 8 9 10
 11 12 13 14 15 16 17 18 19
 4.0 5.0 6.0
 21 22 23 24 25 26 27 28 29 30
 31 32 33 34 35 36 37 38 39
";

/// A whole satellite entry of an ANTEX file.
const WHOLE_SATELLITE_ENTRY: &str = concat!(
    "                                                            START OF ANTENNA\n",
    "BLOCK IIF           G05                                     TYPE / SERIAL NO\n",
    "   G01                                                      START OF FREQUENCY\n",
    "    100.00    200.00    300.00                              NORTH / EAST / UP\n",
    "   G01                                                      END OF FREQUENCY\n",
    "                                                            END OF ANTENNA\n",
);

/// A whole receiver entry of an ANTEX file.
const WHOLE_RECEIVER_ENTRY: &str = concat!(
    "                                                            START OF ANTENNA\n",
    "ANY             NONE                                        TYPE / SERIAL NO\n",
    "   G01                                                      START OF FREQUENCY\n",
    "      1.00      2.00      3.00                              NORTH / EAST / UP\n",
    "   G01                                                      END OF FREQUENCY\n",
    "                                                            END OF ANTENNA\n",
);

/// Pieces of antenna files, so that the made-up input reaches more than the first
/// check of a line.
const PIECES: [&str; 30] = [
    WHOLE_NGS_ENTRY,
    WHOLE_SATELLITE_ENTRY,
    WHOLE_RECEIVER_ENTRY,
    "BLOCK IIA           G01                                     TYPE / SERIAL NO\n",
    "BEIDOU-3M           C19                                     TYPE / SERIAL NO\n",
    "     0.0    14.0   1.0                                      ZEN1 / ZEN2 / DZEN\n",
    "  2015     1     1     0     0    0.0000000                 VALID FROM\n",
    "  2015     1     1     0     0       nan                    VALID UNTIL\n",
    "   C02                                                      START OF FREQUENCY\n",
    "   E07                                                      START OF FREQUENCY\n",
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
    let satellites = file.satellites.iter().all(|entry| {
        let offsets = entry.antenna.offsets.as_flattened();
        let variations = entry.antenna.variations.as_flattened();
        offsets.iter().chain(variations).all(|v| v.is_finite())
    });
    satellites
        && file.antennas.iter().all(|antenna| {
            antenna.phase_centers.iter().all(|center| {
                center.slot < 3
                    && center.offset.as_array().iter().all(|v| v.is_finite())
                    && center.variation.iter().all(|v| v.is_finite())
            })
        })
}

/// Offset (m, east, north, up) and variation (m) of one slot of
/// [`WHOLE_NGS_ENTRY`].
fn whole_entry_values(slot: usize) -> ([f64; 3], Vec<f64>) {
    let (offset, first) = [([2.0, 1.0, 3.0], 1), ([5.0, 4.0, 6.0], 21)][slot];
    (
        offset.map(|v| v * 1e-3),
        (first..first + 19).map(|v| f64::from(v) * 1e-3).collect(),
    )
}

fn close(values: &[f64], expected: &[f64]) -> bool {
    values.len() == expected.len()
        && values
            .iter()
            .zip(expected)
            .all(|(v, e)| (v - e).abs() < 1e-12)
}

/// True when every entry with the name of [`WHOLE_NGS_ENTRY`] has its values.
fn keeps_the_whole_entry(file: &AntennaFile) -> bool {
    file.antennas
        .iter()
        .filter(|antenna| antenna.name == "WHOLE   NONE")
        .all(|antenna| {
            antenna.phase_centers.len() == 2
                && antenna
                    .phase_centers
                    .iter()
                    .enumerate()
                    .all(|(slot, center)| {
                        let (offset, variation) = whole_entry_values(slot);
                        center.slot == slot
                            && close(&center.offset.into_array(), &offset)
                            && close(&center.variation, &variation)
                    })
        })
}

#[test]
fn any_bytes_give_finite_values_in_known_slots() {
    let antex_centers = Cell::new(0_usize);
    let ngs_centers = Cell::new(0_usize);
    let satellites = Cell::new(0_usize);
    check(
        512,
        0x616e_7465,
        prop::collection::vec(part(), 0..48),
        |parts| {
            let bytes = parts.concat();
            let antex = read_antex(bytes.as_slice());
            let ngs = read_ngs(bytes.as_slice());
            for (file, centers) in [(antex, &antex_centers), (ngs, &ngs_centers)] {
                let file = file.map_err(|e| TestCaseError::fail(e.to_string()))?;
                prop_assert!(is_sound(&file));
                prop_assert!(keeps_the_whole_entry(&file));
                let count: usize = file.antennas.iter().map(|a| a.phase_centers.len()).sum();
                centers.set(centers.get() + count);
                satellites.set(satellites.get() + file.satellites.len());
            }
            Ok(())
        },
    );
    // Some of the made-up files give a phase center, with each reader.
    assert!(antex_centers.get() > 0);
    assert!(ngs_centers.get() > 0);
    assert!(satellites.get() > 0);
}
