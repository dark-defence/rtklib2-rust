//! Guard: the notice of the IERS Conventions Software License is the same in every place,
//! and the file `LICENSE` names exactly the source files that hold it.
//!
//! The license asks that its notice is reproduced intact. In `LICENSE` it stands as in
//! the original, without the comment mark of the original; in a Rust file the comment mark
//! `//` stands in place of it. The notice begins and ends with a line of dashes.

use std::collections::BTreeSet;
use std::fs;

mod common;

use common::{CRATES_DIR, is_rust_source, root, walk};

/// Start of the first line of the notice.
const FIRST_LINE_START: &str = "+-----";

/// The line of a Rust file that names the license: a file that has it holds the notice.
const HOLDER_LINE: &str = "//  IERS Conventions Software License";

/// Lines of the notice, from its first line of dashes to its last one.
const NOTICE_LINES: usize = 81;

/// The words in `LICENSE` before the list of the files.
const LIST_START: &str = "covers these files and no other:";

fn read(path: &str) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The notice of `LICENSE`: everything from its first line to the end of the file.
fn license_notice(license: &str) -> Vec<&str> {
    let lines: Vec<&str> = license.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.starts_with(FIRST_LINE_START))
        .expect("LICENSE holds the notice");
    lines[start..].to_vec()
}

/// The files that `LICENSE` names: the indented lines behind `LIST_START`.
fn named_files(license: &str) -> BTreeSet<String> {
    license
        .lines()
        .skip_while(|line| !line.ends_with(LIST_START))
        .skip(1)
        .skip_while(|line| line.is_empty())
        .take_while(|line| !line.is_empty())
        .map(|line| line.trim().to_owned())
        .collect()
}

/// The Rust files that hold the notice.
fn holders() -> BTreeSet<String> {
    let mut sources = Vec::new();
    walk(&root(), CRATES_DIR, is_rust_source, &mut sources);
    sources
        .into_iter()
        .filter(|path| read(path).lines().any(|line| line == HOLDER_LINE))
        .collect()
}

#[test]
fn the_license_file_names_the_files_with_the_notice() {
    let holders = holders();
    assert!(!holders.is_empty());
    assert_eq!(named_files(&read("LICENSE")), holders);
}

#[test]
fn every_copy_of_the_notice_is_the_same() {
    let license = read("LICENSE");
    let notice = license_notice(&license);
    assert_eq!(notice.len(), NOTICE_LINES);
    let last = notice.last().copied().unwrap_or_default();
    assert!(last.starts_with("-----"), "{last}");
    for path in holders() {
        let text = read(&path);
        let mut lines = text
            .lines()
            .skip_while(|line| !line.starts_with("//+-----"));
        for (number, want) in notice.iter().enumerate() {
            let got = lines.next().and_then(|line| line.strip_prefix("//"));
            assert_eq!(
                got,
                Some(*want),
                "{path}: line {} of the notice",
                number + 1
            );
        }
        // Nothing is added to the block.
        assert_eq!(lines.next(), Some(""), "{path}: after the notice");
    }
}
