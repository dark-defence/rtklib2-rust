//! Items that more than one test file of this crate uses: the workspace root, the folder
//! `crates`, the walk below the root, the test for a Rust source file, the line starts of
//! Rust attributes and comments, and the name start of tests that need receiver logs.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use std::fs;
use std::path::{Path, PathBuf};

/// Name start of a test that needs receiver logs.
pub const LOCAL_TEST_NAME: &str = "local_";

/// Folder that holds the crates.
pub const CRATES_DIR: &str = "crates";

/// Folder name that the walk never enters (build output).
const SKIPPED_DIR: &str = "target";

/// Output folders of the fuzz tool, skipped by exact path (not in Git).
const SKIPPED_PATHS: [&str; 3] = [
    "crates/rtklib2-fuzz/corpus",
    "crates/rtklib2-fuzz/artifacts",
    "crates/rtklib2-fuzz/coverage",
];

/// Workspace root: two folders above the folder of crate `rtklib2`.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

/// Adds the files below `rel` (a path with `/`) that `keep` accepts; it does not enter a
/// folder named `target` or a path of `SKIPPED_PATHS`. A folder that cannot be read fails
/// the test. The order of `out` is not fixed; the caller sorts it.
pub fn walk(root: &Path, rel: &str, keep: fn(&str) -> bool, out: &mut Vec<String>) {
    let dir = root.join(rel);
    let names: Vec<(String, bool)> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read folder {}: {e}", dir.display()))
        .map(|entry| {
            let entry = entry.expect("folder entry");
            let kind = entry.file_type().expect("file type");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, kind.is_dir())
        })
        .collect();
    for (name, is_dir) in names {
        let child = format!("{rel}/{name}");
        if is_dir {
            if name != SKIPPED_DIR && !SKIPPED_PATHS.contains(&child.as_str()) {
                walk(root, &child, keep, out);
            }
        } else if keep(&name) {
            out.push(child);
        }
    }
}

/// Start of an attribute, as a trimmed line.
pub const ATTRIBUTE_START: &str = "#[";

/// Start of a Rust line comment.
pub const COMMENT_START: &str = "//";

/// Start of an ignore attribute, as a trimmed line.
pub const IGNORE_START: &str = "#[ignore";

/// True for the name or path of a Rust source file.
pub fn is_rust_source(name: &str) -> bool {
    name.ends_with(".rs")
}
