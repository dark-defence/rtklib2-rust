//! Rules of the sources with corrections of [`Navigation::satellite_state_from`] and of
//! the store of corrections in [`Navigation`]. The values against RTKLIB-EX are checked in
//! `crates/rtklib2-formats/tests`.

use super::*;
use crate::corrections::{ClockCorrection, CorrectionPart, Corrections, Validity};

fn store_with(offset: f64) -> Corrections {
    let validity = Validity::new(week_time(0.0), 5.0, 1);
    let mut store = Corrections::default();
    let clock = ClockCorrection::new(validity, [offset, 0.0, 0.0]);
    store.apply(gps(1), CorrectionPart::Clock(clock));
    store
}

// Source: the documentation of the three methods and of `Navigation::merge`.
#[test]
fn the_store_of_corrections_is_kept_and_merged() {
    let mut nav = Navigation::new(Vec::new(), None);
    assert_eq!(nav.corrections(), None);
    let empty = nav.clone();
    assert!(nav.corrections_mut().satellites().is_empty());
    assert_ne!(nav, empty, "an empty store is a store");
    *nav.corrections_mut() = store_with(1.0);
    assert_eq!(nav.corrections(), Some(&store_with(1.0)));

    // A container with no store keeps the one of `self`; one with a store replaces it.
    nav.merge(Navigation::new(Vec::new(), None));
    assert_eq!(nav.corrections(), Some(&store_with(1.0)));
    let mut other = Navigation::new(Vec::new(), None);
    other.set_corrections(Some(store_with(2.0)));
    assert_ne!(nav, other);
    nav.merge(other);
    assert_eq!(nav.corrections(), Some(&store_with(2.0)));

    nav.set_corrections(None);
    assert_eq!(nav, empty);
}
