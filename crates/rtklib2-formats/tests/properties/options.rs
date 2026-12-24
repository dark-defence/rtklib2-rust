//! Option files: the reader on any bytes, `set` with the text of each value, and
//! the writer with sets of both.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_formats::options::{OptionSet, OptionValue, read_options};
use std::cell::Cell;

/// Pieces of option files, so that the made-up input reaches more than the first
/// check of a line.
const PIECES: [&str; 27] = [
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
    "\u{85}",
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
            let taken = set.set(key, &text);
            prop_assert!(taken.is_ok(), "{}: {:?}", key, taken);
        }
        prop_assert_eq!(&set, &read);
        reads_back(&read)
    });
    assert!(notes.get() > 100 && taken.get() > 100, "weak input");
}

/// A set that is written and read again is equal and gives no note.
fn reads_back(set: &OptionSet) -> Result<(), TestCaseError> {
    let mut file = Vec::new();
    prop_assert!(set.write(&mut file, "property").is_ok());
    let (read, notes) = read_options(&file[..]).unwrap();
    prop_assert!(notes.is_empty(), "{:?}", notes);
    prop_assert_eq!(&read, set);
    Ok(())
}

/// Characters of made-up texts.
const CHARACTERS: [char; 12] = [
    'a', ' ', '=', ':', ',', '\t', '\r', '\x1b', '"', '\u{85}', '\u{e9}', '\u{fffd}',
];

/// Values to offer to `set` for one key, each kind of value once. `set` takes
/// those that fit the kind of the key.
fn values() -> impl Strategy<Value = Vec<String>> {
    // Any finite bits; the harness takes no rejected value.
    let number = any::<u64>().prop_map(|bits| {
        let number = f64::from_bits(bits);
        if number.is_finite() { number } else { 0.0 }
    });
    let text = prop::collection::vec(prop::sample::select(&CHARACTERS[..]), 0..12);
    let mask = prop::collection::vec(number.clone(), 9);
    let satellites = prop::sample::subsequence(&["G07", "+G30", "R14", "+E14", "S21"][..], 0..5);
    (any::<i32>(), number, 0..10_u8, text, mask, satellites).prop_map(
        |(integer, number, word, text, mask, satellites)| {
            let mask: Vec<String> = mask.iter().map(|level| format!("{level:e}")).collect();
            vec![
                integer.to_string(),
                format!("{number:e}"),
                word.to_string(),
                text.into_iter().collect(),
                mask.join(","),
                satellites.join(" "),
            ]
        },
    )
}

#[test]
fn a_set_of_any_values_is_read_back_from_its_file() {
    let keys: Vec<&str> = OptionSet::default().iter().map(|(key, _)| key).collect();
    let taken = [(); 4].map(|()| Cell::new(0_usize));
    let strategy = prop::collection::vec((0..keys.len(), values()), 0..64);
    check(256, 0x0f18, strategy, |changes| {
        let mut set = OptionSet::default();
        for (key, values) in changes {
            for value in values {
                if set.set(keys[key], &value).is_ok() {
                    let kind = match set.get(keys[key]) {
                        Some(OptionValue::Integer(_)) => 0,
                        Some(OptionValue::Number(_)) => 1,
                        Some(OptionValue::Choice { .. }) => 2,
                        _ => 3,
                    };
                    taken[kind].set(taken[kind].get() + 1);
                }
            }
        }
        reads_back(&set)
    });
    let taken = taken.map(|count| count.get());
    assert!(
        taken.iter().all(|count| *count > 100),
        "weak input: {taken:?}"
    );
}
