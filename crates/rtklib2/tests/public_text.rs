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

/// One finding: file, line number (from 1), rule id and the matched text.
#[derive(Debug, PartialEq)]
struct Hit {
    path: String,
    line: usize,
    rule: &'static str,
    text: String,
}

/// A rule: tries to match at byte `i` and returns the end of the match. Arguments: the
/// line, the line folded to ASCII lower case (same length), the start.
type Matcher = fn(&[u8], &[u8], usize) -> Option<usize>;

/// Role words (whole words, case-insensitive, with an optional plural `s`).
const WORDS: [&str; 10] = [
    "planner",
    "coordinator",
    "implementer",
    "reviewer",
    "tester",
    "amendment",
    "epic",
    "milestone",
    "jira",
    "ticket",
];

/// Phrases (substrings, case-insensitive). A `true` flag: a digit must follow.
const PHRASES: [(&str, bool); 4] = [
    ("task record", false),
    ("slice s", true),
    ("design section ", true),
    ("design, section ", true),
];

/// Names of local rule files and folders (substrings, case-insensitive).
const LOCAL_NAMES: [&str; 6] = [
    "docs/engineering",
    "docs/superpowers",
    "rtklib_report",
    "agents.md",
    "claude.md",
    ".agents/",
];

/// Start byte of a comment line in `.gitignore`.
const COMMENT_START: u8 = b'#';

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// True when the byte before `i` is not a word byte (or `i` is the start).
fn edge_before(line: &[u8], i: usize) -> bool {
    i == 0 || !is_word(line[i - 1])
}

/// True when the byte at `i` is not a word byte (or `i` is the end).
fn edge_after(line: &[u8], i: usize) -> bool {
    i >= line.len() || !is_word(line[i])
}

/// End of `word` at `i` in `low` with an optional plural `s`, then a word edge.
fn word_end(low: &[u8], i: usize, word: &str) -> Option<usize> {
    if !edge_before(low, i) || !low[i..].starts_with(word.as_bytes()) {
        return None;
    }
    let end = i + word.len();
    if low.get(end) == Some(&b's') && edge_after(low, end + 1) {
        return Some(end + 1);
    }
    edge_after(low, end).then_some(end)
}

/// Task key: `RR-` and a digit.
fn task_key(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    let ok = line[i..].starts_with(b"RR-") && line.get(i + 3).is_some_and(u8::is_ascii_digit);
    ok.then_some(i + 4)
}

/// Role word.
fn role_word(_line: &[u8], low: &[u8], i: usize) -> Option<usize> {
    WORDS.iter().find_map(|w| word_end(low, i, w))
}

/// Phrase of a task record.
fn record_phrase(_line: &[u8], low: &[u8], i: usize) -> Option<usize> {
    PHRASES.iter().find_map(|(phrase, digit)| {
        let end = i + phrase.len();
        let found = low[i..].starts_with(phrase.as_bytes());
        let tail = !*digit || low.get(end).is_some_and(u8::is_ascii_digit);
        (found && tail).then_some(end + usize::from(*digit))
    })
}

/// Name of a local rule file or folder.
fn local_name(_line: &[u8], low: &[u8], i: usize) -> Option<usize> {
    LOCAL_NAMES
        .iter()
        .find(|n| low[i..].starts_with(n.as_bytes()))
        .map(|n| i + n.len())
}

/// The rules in order: id and matcher.
const RULES: [(&str, Matcher); 4] = [
    ("G1", task_key),
    ("G2", role_word),
    ("G3", record_phrase),
    ("G4", local_name),
];

/// Hits of one file text. Lines split at LF; one CR at the end of a line is dropped.
/// In `.gitignore` only comment lines are read.
fn scan_text(path: &str, text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if path == ".gitignore" && line.as_bytes().first() != Some(&COMMENT_START) {
            continue;
        }
        let low = line.to_ascii_lowercase();
        for (rule, matcher) in RULES {
            let found = (0..line.len())
                .find_map(|i| matcher(line.as_bytes(), low.as_bytes(), i).map(|e| (i, e)));
            if let Some((start, end)) = found {
                let text = String::from_utf8_lossy(&line.as_bytes()[start..end]).into_owned();
                hits.push(Hit {
                    path: path.to_string(),
                    line: index + 1,
                    rule,
                    text,
                });
            }
        }
    }
    hits
}

/// The report lines of all hits: `path:line: rule match`.
fn report(hits: &[Hit]) -> Vec<String> {
    hits.iter()
        .map(|h| format!("{}:{}: {} {}", h.path, h.line, h.rule, h.text))
        .collect()
}

#[test]
fn files_of_the_repository_hold_no_internal_text() {
    let root = root();
    let files = file_set(&root);
    println!("public_text: {} files", files.len());
    let mut hits = Vec::new();
    for rel in &files {
        let bytes = fs::read(root.join(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
        hits.extend(scan_text(rel, &String::from_utf8_lossy(&bytes)));
    }
    let lines = report(&hits);
    assert!(
        lines.is_empty(),
        "internal text in {} places:\n{}",
        lines.len(),
        lines.join("\n")
    );
}
