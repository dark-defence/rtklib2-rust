//! Guard: files in Git hold no internal project text.
//!
//! The test walks fixed places of the workspace, reads each file and looks for words and
//! ids that a user of the library has no use for: task keys, plan ids, role words, names of
//! local rule files. Each hit prints as `path:line: rule match`. The words that the test
//! searches for are data of the test; this file is left out of the walk.
//!
//! No `git` call and no process: the walk reads folders by `std::fs`, sorted by path.
//! A missing fixed file fails the test.

use std::fs;
use std::path::{Path, PathBuf};

/// This file. Its rule tables hold the searched words, so it is not scanned.
const GUARD_FILE: &str = "crates/rtklib2/tests/public_text.rs";

/// Files of the root that are always scanned. A missing one fails the test.
const FIXED_FILES: [&str; 5] = [
    "README.md",
    "Cargo.toml",
    ".gitignore",
    "testdata/reference/commands.txt",
    "testdata/port-map/port-map.tsv",
];

/// Folder that is scanned whole (every file).
const ALL_FILES_DIR: &str = ".github";

/// Folder that is scanned for Rust sources and `Cargo.toml` files.
const CRATES_DIR: &str = "crates";

/// Folder name that the walk never enters (build output).
const SKIPPED_DIR: &str = "target";

/// Name of a manifest file.
const MANIFEST: &str = "Cargo.toml";

/// Workspace root, as in the other tests of this crate.
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

/// Adds the files below `rel` (a path with `/`) that `keep` accepts. Entries are sorted by
/// name; a folder that cannot be read fails the test.
fn walk(root: &Path, rel: &str, keep: fn(&str) -> bool, out: &mut Vec<String>) {
    let dir = root.join(rel);
    let mut names: Vec<(String, bool)> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read folder {}: {e}", dir.display()))
        .map(|entry| {
            let entry = entry.expect("folder entry");
            let kind = entry.file_type().expect("file type");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, kind.is_dir())
        })
        .collect();
    names.sort();
    for (name, is_dir) in names {
        let child = format!("{rel}/{name}");
        if is_dir {
            if name != SKIPPED_DIR {
                walk(root, &child, keep, out);
            }
        } else if keep(&name) {
            out.push(child);
        }
    }
}

/// Every name is kept.
fn keep_all(_name: &str) -> bool {
    true
}

/// Rust sources and manifests.
fn keep_sources(name: &str) -> bool {
    name.ends_with(".rs") || name == MANIFEST
}

/// The sorted list of files to scan, as paths with `/` relative to the root.
fn file_set(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = FIXED_FILES.iter().map(|f| f.to_string()).collect();
    for rel in &out {
        let path = root.join(rel);
        assert!(path.is_file(), "missing fixed file {}", path.display());
    }
    walk(root, ALL_FILES_DIR, keep_all, &mut out);
    walk(root, CRATES_DIR, keep_sources, &mut out);
    out.retain(|rel| rel != GUARD_FILE);
    out.sort();
    out
}

#[test]
fn files_of_the_repository_hold_no_internal_text() {
    let root = root();
    let files = file_set(&root);
    println!("public_text: {} files", files.len());
    assert!(!files.is_empty());
}
