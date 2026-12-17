//! Replay test: runs the harness functions on a stable compiler, with no
//! libFuzzer. It holds the list of targets together with the manifest, the
//! files in `fuzz_targets` and the rows of the CI job `fuzz`, runs the short
//! inputs through every target and each stored fuzzer input through its own
//! target, and holds the `-max_len` of the commands equal to `MAX_INPUT_LEN`.
//! The unit tests in `src/tests.rs` check that each target reaches its decoder.
//!
//! Stored inputs are in `testdata/fuzz/<target>/` of the repository. A missing
//! folder holds no input. Names that start with a dot (files of the system, for
//! example `.DS_Store`) are skipped.

use std::fs;
use std::path::{Path, PathBuf};

use rtklib2_fuzz::{CONTROL_MARK, MAX_INPUT_LEN, TARGETS};

/// Flag of libFuzzer that sets the largest input.
const MAX_LEN_FLAG: &str = "-max_len=";

/// The workflow file of CI, from the folder of the crate.
const CI_WORKFLOW: &str = "../../.github/workflows/ci.yml";

/// Start of a row of the matrix of the CI job `fuzz`.
const FUZZ_ROW: &str = "- { target: ";

/// A text file.
fn read_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The manifest of the crate.
fn manifest() -> String {
    read_text(&Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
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

/// Sorted names of the entries of a folder, without the names that start with a
/// dot.
fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read folder {}: {e}", dir.display()))
        .map(|entry| {
            let entry = entry.unwrap_or_else(|e| panic!("read entry in {}: {e}", dir.display()));
            entry.file_name().to_string_lossy().into_owned()
        })
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    names
}

#[test]
fn targets_match_the_manifest() {
    let names: Vec<String> = TARGETS.iter().map(|(name, _)| name.to_string()).collect();
    let mut bins = manifest_bins(&manifest());
    bins.sort();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz_targets");
    let mut stems: Vec<String> = entry_names(&folder)
        .iter()
        .map(|file| file.strip_suffix(".rs").unwrap_or(file).to_string())
        .collect();
    stems.sort();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "TARGETS is not sorted by name");
    assert_eq!(names, bins, "TARGETS and the [[bin]] blocks differ");
    assert_eq!(names, stems, "TARGETS and the files in fuzz_targets differ");
    for name in &names {
        let text = read_text(&folder.join(format!("{name}.rs")));
        let call = format!("rtklib2_fuzz::{name}(data)");
        assert!(
            text.contains(&call),
            "fuzz_targets/{name}.rs does not call {call}"
        );
    }
}

#[test]
fn entry_names_skip_dot_names() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("entry_names_skip_dot_names");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("make {}: {e}", dir.display()));
    for name in [".DS_Store", "b", "a"] {
        fs::write(dir.join(name), b"x").unwrap_or_else(|e| panic!("write {name}: {e}"));
    }
    assert_eq!(entry_names(&dir), ["a", "b"]);
}

#[test]
fn short_inputs_give_no_panic() {
    for (name, run) in TARGETS {
        println!("target {name}, empty input");
        run(&[]);
        for byte in 0..=u8::MAX {
            println!("target {name}, input byte {byte}");
            run(&[byte]);
            println!("target {name}, mark and byte {byte}");
            run(&[CONTROL_MARK[0], CONTROL_MARK[1], byte]);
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
                    meta.len() <= MAX_INPUT_LEN as u64,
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

#[test]
fn max_len_of_the_commands_is_the_limit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in ["src/lib.rs", CI_WORKFLOW] {
        let text = read_text(&root.join(file));
        let mut found = 0;
        for (index, _) in text.match_indices(MAX_LEN_FLAG) {
            let digits: String = text[index + MAX_LEN_FLAG.len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            assert_eq!(
                digits,
                MAX_INPUT_LEN.to_string(),
                "{file}: {MAX_LEN_FLAG}{digits}"
            );
            found += 1;
        }
        assert!(found > 0, "no {MAX_LEN_FLAG} in {file}");
    }
}

// The CI job `fuzz` runs the targets of its matrix rows: a target with no row
// is never fuzzed. A check that the two lists agree, with no outside value.
#[test]
fn fuzz_job_of_ci_runs_every_target() {
    let text = read_text(&Path::new(env!("CARGO_MANIFEST_DIR")).join(CI_WORKFLOW));
    let mut rows: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix(FUZZ_ROW))
        .map(|rest| rest.split_once(',').map_or(rest, |(name, _)| name).trim())
        .collect();
    rows.sort();
    let names: Vec<&str> = TARGETS.iter().map(|(name, _)| *name).collect();
    assert_eq!(rows, names, "targets of the CI job fuzz and TARGETS differ");
}
