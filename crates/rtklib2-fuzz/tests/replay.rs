//! Replay test: runs the harness functions on a stable compiler, with no
//! libFuzzer. It holds the list of targets together and runs the short inputs and
//! the stored fuzzer inputs through every target.
//!
//! Stored inputs are in `testdata/fuzz/<target>/` of the repository. A missing
//! folder holds no input.

use std::fs;
use std::path::{Path, PathBuf};

use rtklib2_fuzz::TARGETS;

/// libFuzzer cuts an input to this number of bytes (its default `-max_len`).
const MAX_INPUT_LEN: u64 = 65536;

/// The manifest of the crate.
fn manifest() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The `name` of each `[[bin]]` block of the manifest.
fn manifest_bins(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_bin = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_bin = line == "[[bin]]";
        } else if in_bin && let Some(value) = line.strip_prefix("name = ") {
            names.push(value.trim_matches('"').to_string());
            in_bin = false;
        }
    }
    names
}

/// Sorted names of the entries of a folder.
fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read folder {}: {e}", dir.display()))
        .map(|entry| {
            let entry = entry.unwrap_or_else(|e| panic!("read entry in {}: {e}", dir.display()));
            entry.file_name().to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn targets_match_the_manifest() {
    let names: Vec<String> = TARGETS.iter().map(|(name, _)| name.to_string()).collect();
    let mut bins = manifest_bins(&manifest());
    bins.sort();
    let mut stems: Vec<String> =
        entry_names(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz_targets"))
            .iter()
            .map(|file| file.strip_suffix(".rs").unwrap_or(file).to_string())
            .collect();
    stems.sort();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "TARGETS is not sorted by name");
    assert_eq!(names, bins, "TARGETS and the [[bin]] blocks differ");
    assert_eq!(names, stems, "TARGETS and the files in fuzz_targets differ");
}

#[test]
fn short_inputs_give_no_panic() {
    for (name, run) in TARGETS {
        run(&[]);
        for byte in 0..=u8::MAX {
            println!("target {name}, input byte {byte}");
            run(&[byte]);
        }
    }
}

#[test]
fn stored_inputs_give_no_panic() {
    let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/fuzz");
    let mut counts = vec![0_usize; TARGETS.len()];
    if root.is_dir() {
        for folder in entry_names(&root) {
            let Some(index) = TARGETS.iter().position(|(name, _)| *name == folder) else {
                panic!("folder {folder} in testdata/fuzz is not the name of a target");
            };
            let dir = root.join(&folder);
            assert!(dir.is_dir(), "{folder} in testdata/fuzz is not a folder");
            for file in entry_names(&dir) {
                let path = dir.join(&file);
                let meta =
                    fs::metadata(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
                assert!(meta.is_file(), "{folder}/{file} is not a file");
                assert!(
                    meta.len() <= MAX_INPUT_LEN,
                    "{folder}/{file} has {} bytes, more than {MAX_INPUT_LEN}",
                    meta.len()
                );
                let bytes =
                    fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
                println!("replay {folder}/{file}");
                (TARGETS[index].1)(&bytes);
                counts[index] += 1;
            }
        }
    }
    for ((name, _), count) in TARGETS.iter().zip(&counts) {
        println!("{name}: {count} stored inputs");
    }
}
