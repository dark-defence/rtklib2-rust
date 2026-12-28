//! ERP and BLQ files: the readers on any bytes.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::earth::EarthOrientationTable;
use rtklib2_core::time::Time;
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::erp::read_erp;
use std::cell::Cell;

/// Pieces of ERP files, so that the made-up input reaches the records.
const ERP_PIECES: [&str; 11] = [
    "version 2\n",
    "MJD X Y UT1-UTC LOD\n",
    "UT1-TAI\n",
    "56228.50 145507 311622 3469742 10253 4 5 0 8 0 0 0 -996 163\n",
    "57754.5 1-2+3 4\r\n",
    "99999999999999999999999999 1 2 3 4\n",
    "-99999999999999999999999999 1 2 3 4\n",
    "1.2.3 4 5 6 7\n",
    "- + .\n",
    "1 2 3 4 ",
    "\0",
];

/// Pieces of BLQ files.
const BLQ_PIECES: [&str; 9] = [
    "  STATION\n",
    " 1 2 3 4 5 6 7 8 9 10 11\n 1 2 3 4 5 6 7 8 9 10 11\n 1 2 3 4 5 6 7 8 9 10 11\n",
    "$$ comment\n",
    " 1 2 3 4 5 6 7 8 9 10 11\n",
    " .1 .2 .3 .4 .5 .6 .7 .8 .9 1D1 -1d400 words\n",
    " 1 2 3 4 5 6 7 8 9 10\n",
    " -1e308 0 -0 1e308 5 6 7 8 9 10 nan\n",
    "\r\n",
    "station ",
];

fn text(pieces: &'static [&'static str]) -> impl Strategy<Value = Vec<u8>> {
    let part = prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..24),
        12 => prop::sample::select(pieces).prop_map(|piece| piece.as_bytes().to_vec()),
    ];
    prop::collection::vec(part, 0..32).prop_map(|parts| parts.concat())
}

#[test]
fn any_bytes_give_finite_earth_rotation_records() {
    let found = Cell::new(0_usize);
    check(512, 0x6572_7020, text(&ERP_PIECES), |bytes| {
        let records = read_erp(bytes.as_slice()).map_err(|e| TestCaseError::fail(e.to_string()))?;
        for r in &records {
            let values = [r.mjd, r.xp, r.yp, r.xp_rate, r.yp_rate, r.ut1_utc, r.lod];
            prop_assert!(values.iter().all(|v| v.is_finite()));
        }
        found.set(found.get() + records.len());
        let table = EarthOrientationTable::try_new(records)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        let time = Time::from_mjd(56228.75).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(table.at(time).is_some(), !table.records().is_empty());
        Ok(())
    });
    assert!(found.get() > 0);
}

#[test]
fn any_bytes_give_finite_ocean_loading() {
    let found = Cell::new(0_usize);
    check(1024, 0x626c_7120, text(&BLQ_PIECES), |bytes| {
        let loading = find_ocean_loading(bytes.as_slice(), "station")
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        if let Some(loading) = loading {
            let values = [loading.amplitudes_m, loading.phases_deg];
            let finite = |v: &f64| v.is_finite();
            prop_assert!(values.as_flattened().as_flattened().iter().all(finite));
            found.set(found.get() + 1);
        }
        Ok(())
    });
    assert!(found.get() > 0);
}
