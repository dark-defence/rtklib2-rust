//! SP3 and RINEX clock files: the readers on any bytes.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::precise::{PreciseProducts, SatelliteAntenna};
use rtklib2_formats::rinex::read_clock;
use rtklib2_formats::sp3::read_sp3;
use std::cell::Cell;

/// Pieces of SP3 files, so that the made-up input reaches the records.
const SP3_PIECES: [&str; 12] = [
    "%c G  cc TAI\n",
    "%f  1.2500000  1.025000000\n",
    "%f    1.0E300      1.0E300\n",
    "*  2010  7  1  0  0  0.00000000\n",
    "*  2010  7  1  0 15  0.00000000\n",
    "*  999999999999999999 7  1  0  0  0.0\n",
    "PG05 -25251.856884   1285.343331  -8289.755668    -10.679384\n",
    "PR13      1e308         -1e308         1e300     999999.999999 99 99 99 999\n",
    "PJ02  1.0  2.0  3.0\n",
    "EOF\n",
    "\r\n",
    "PG05",
];

/// Pieces of clock files after the header.
const CLOCK_PIECES: [&str; 7] = [
    "AS G05  2010 07 01 00 00  0.000000  2   -1.067938443455e-05  1.0e-11\n",
    "AS G05  2010 07 01 00 00 30.000000  1    1.0e300\n",
    "AS R13  2010 07 01 00 00 30.000000  2    1.0e-6              1.0e39\n",
    "AS G12  999999999999 07 01 00 00  0.000000  1   1.0e-6\n",
    "AR STAT 2010 07 01 00 00  0.000000  1    1.0e-6\n",
    "AS G31  2010 07 01 00 01  0.000000  1    0.0\n",
    "\r\n",
];

const CLOCK_HEADER: &str = concat!(
    "     3.00           C                                       RINEX VERSION / TYPE\n",
    "                                                            END OF HEADER\n",
);

fn text(head: &'static str, pieces: &'static [&'static str]) -> impl Strategy<Value = Vec<u8>> {
    let part = prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..24),
        12 => prop::sample::select(pieces).prop_map(|piece| piece.as_bytes().to_vec()),
    ];
    let body = prop::collection::vec(part, 0..48).prop_map(|parts| parts.concat());
    let head = prop_oneof![9 => Just(head), 1 => Just("")];
    (head, body).prop_map(|(head, body)| [head.as_bytes(), &body].concat())
}

/// The values at the first record must not panic.
fn ask(
    products: &PreciseProducts,
    first: Option<(rtklib2_core::sat::Satellite, rtklib2_core::time::Time)>,
) {
    if let Some((satellite, time)) = first {
        let antenna = SatelliteAntenna::new([[1.0; 3]; 2]);
        let _ = products.clock(satellite, time);
        let _ = products.state(satellite, time, Some(&antenna));
    }
}

#[test]
fn any_bytes_give_finite_orbit_records() {
    let found = Cell::new(0_usize);
    let input = text("#cP2010  7  1\n", &SP3_PIECES);
    check(1024, 0x7370_3320, input, |bytes| {
        let epochs = read_sp3(bytes.as_slice()).map_err(|e| TestCaseError::fail(e.to_string()))?;
        for record in epochs.iter().flat_map(|e| &e.records) {
            if let Some(position) = record.position {
                prop_assert!(position.into_array().iter().all(|v| v.is_finite()));
            }
            prop_assert!(record.position_std.iter().all(|v| v.is_finite()));
            prop_assert!(record.clock.is_none_or(f64::is_finite));
            prop_assert!(record.clock_std.is_finite());
            found.set(found.get() + 1);
        }
        let first = epochs
            .iter()
            .find_map(|e| e.records.first().map(|r| (r.satellite, e.time)));
        let mut products = PreciseProducts::default();
        products
            .orbits
            .add(epochs)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        ask(&products, first);
        Ok(())
    });
    assert!(found.get() > 0);
}

#[test]
fn any_bytes_give_finite_clock_records() {
    let found = Cell::new(0_usize);
    let input = text(CLOCK_HEADER, &CLOCK_PIECES);
    check(1024, 0x636c_6b20, input, |bytes| {
        // Any error is a right answer.
        let Ok(epochs) = read_clock(bytes.as_slice()) else {
            return Ok(());
        };
        for record in epochs.iter().flat_map(|e| &e.records) {
            prop_assert!(record.bias.is_finite() && record.std.is_finite());
            found.set(found.get() + 1);
        }
        let first = epochs
            .iter()
            .find_map(|e| e.records.first().map(|r| (r.satellite, e.time)));
        let mut products = PreciseProducts::default();
        products
            .clocks
            .add(epochs)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        ask(&products, first);
        Ok(())
    });
    assert!(found.get() > 0);
}
