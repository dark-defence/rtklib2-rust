//! Option files: the reader on any bytes, and `set` with the text of each value.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_formats::options::{OptionSet, read_options};
use std::cell::Cell;

/// Pieces of option files, so that the made-up input reaches more than the first
/// check of a line.
const PIECES: [&str; 26] = [
    "\npos1-elmask=",
    "\npos1-exclsats=",
    "\npos1-snrmask_L1=",
    "\npos2-rejionno=",
    "\npos2-rejphase=",
    "\nout-fieldsep=",
    "\nmisc-pppopt=",
    "\npos1-navsys=",
    "\npos1-ionoopt=",
    "=",
    " ",
    "#",
    "\n",
    "\r",
    "\t",
    "\0",
    ",",
    "+",
    "G07",
    "S21",
    "dual",
    "-",
    "0x",
    "1e999",
    "38.5",
    "\u{e9}",
];

fn part() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        2 => prop::collection::vec(any::<u8>(), 0..16),
        8 => prop::sample::select(&PIECES[..]).prop_map(|piece| piece.as_bytes().to_vec()),
    ]
}

#[test]
fn any_bytes_give_a_set_that_takes_its_own_texts() {
    let (notes, taken) = (Cell::new(0_usize), Cell::new(0_usize));
    let strategy = prop::collection::vec(part(), 0..48).prop_map(|parts| parts.concat());
    check(512, 0x0f17, strategy, |bytes| {
        let (read, found) = read_options(&bytes[..]).unwrap();
        notes.set(notes.get() + found.len());
        if read != OptionSet::default() {
            taken.set(taken.get() + 1);
        }
        let mut set = read.clone();
        for (key, value) in read.iter() {
            let text = value.to_string();
            // A file can give a control character in a text, which `set` refuses.
            if let Err(error) = set.set(key, &text) {
                let control = text.chars().any(|c| c.is_control() && c != '\t');
                prop_assert!(control, "{key}: {error}");
            }
        }
        prop_assert_eq!(&set, &read);
        Ok(())
    });
    assert!(notes.get() > 100 && taken.get() > 100, "weak input");
}
