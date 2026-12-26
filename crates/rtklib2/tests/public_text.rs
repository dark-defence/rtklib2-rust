//! Guard: files in Git hold no internal project text.
//!
//! The test walks fixed places of the workspace (fixed files of the root and of
//! `testdata`, and the folders `.github`, `guide` and `crates`), reads each file and
//! looks for words and ids that a user of the library has no use for, such as task keys,
//! plan ids, role words and names of local rule files. Each hit prints as
//! `path:line: rule match`. The words that the test searches for are data of the test,
//! so this test leaves this file out.
//!
//! No `git` call and no child process: the walk reads folders by `std::fs`; the file
//! list is sorted by path. A missing fixed file fails the test.
//!
//! A second test has its own, wider file set (the root files, `.github`, `guide`,
//! `crates` and `testdata`, this file too) and three more rules. G10: no Cyrillic letter
//! (U+0400 to U+052F) in a path or in the text of a file; a file is text when it is
//! valid UTF-8, so binary logs are not read for this rule. G11: the word `Basic`, one or
//! more spaces or tabs, then a run of 4 or more characters of A to Z, a to z, 0 to 9,
//! `+`, `/`, `=`, is a hit, unless the run is the made-up user and password of the
//! tests. G12: a password in the user part of a URL (after `://`, before the last `@`)
//! is a hit, unless it is one of the made-up passwords of the tests. G11 and G12 also
//! read a file that is not valid UTF-8. A G11 or G12 hit prints the length of the value,
//! never the value. No rule reads the text of the fuzzer inputs under `testdata/fuzz`.
//! The folders where the fuzz tool writes its output are not in Git and are skipped.
//!
//! Rule G13 reads only the Rust sources below `crates`. It forbids a place in the C
//! source of RTKLIB-EX: a path of the C tree, the name of a C file, a line number of C,
//! a quoted C name or a C pointer access. These places live in the two guide pages, in
//! `testdata/reference/commands.txt` and in the port map data file; this rule does not
//! read them.
//!
//! Rule G14 holds the folder of the guide pictures, `guide/images/`. A PNG picture there
//! is not read by rules G1 to G9 (its bytes are no text). It must be a whole PNG file
//! that holds only the chunks of the picture itself, so no text or time goes along, with
//! nothing after its end, and at most `PICTURE_LIMIT` bytes. A SVG picture is text and
//! stays under rules G1 to G9. Any other file there is a hit. A G14 hit has line 0.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

mod common;

use common::{CRATES_DIR, is_rust_source, root, walk};

/// This file. Its tables hold the words of rules G1 to G9, so their walk leaves it out.
/// The wide walk reads it: its made-up hits of G10 to G12 are built at run time.
const GUARD_FILE: &str = "crates/rtklib2/tests/public_text.rs";

/// Files of the root that are always scanned. A missing one fails the test.
const FIXED_FILES: [&str; 6] = [
    "README.md",
    "Cargo.toml",
    ".gitignore",
    "testdata/reference/commands.txt",
    "testdata/port-map/port-map.tsv",
    "testdata/coverage/floors.tsv",
];

/// Folder that is scanned whole (every file).
const ALL_FILES_DIR: &str = ".github";

/// Folder of the user guide: Markdown pages, scanned whole.
const GUIDE_DIR: &str = "guide";

/// Root files that the wide walk always reads. A missing one fails the test.
const WIDE_FIXED_FILES: [&str; 6] = [
    "README.md",
    "LICENSE",
    "Cargo.toml",
    "Cargo.lock",
    ".gitignore",
    ".gitattributes",
];

/// Folders that the wide walk reads whole.
const WIDE_DIRS: [&str; 4] = [ALL_FILES_DIR, GUIDE_DIR, CRATES_DIR, "testdata"];

/// Folder of fuzzer inputs: bytes made by a tool, never read for text.
const FUZZ_INPUT_DIR: &str = "testdata/fuzz";

/// The made-up user and password (`user:pw`, base 64) that tests may send.
const MADE_UP_CREDENTIAL: &str = "dXNlcjpwdw==";

/// Name of a manifest file.
const MANIFEST: &str = "Cargo.toml";

/// Folder of the guide pictures, as the start of a path.
const IMAGE_DIR_PREFIX: &str = "guide/images/";

/// End of the name of a picture that is bytes (rule G14).
const PNG_EXTENSION: &str = ".png";

/// End of the name of a picture that is text (rules G1 to G9).
const SVG_EXTENSION: &str = ".svg";

/// Largest size of a PNG picture, bytes. A larger one slows the front page.
const PICTURE_LIMIT: usize = 600_000;

/// First bytes of a PNG file (W3C PNG, third edition, section 5.2).
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Size of the length field and of the type field of a PNG chunk, bytes (W3C PNG, third
/// edition, section 5.3).
const PNG_FIELD: usize = 4;

/// Bytes of a PNG chunk around its data: length, type and CRC (W3C PNG, third edition,
/// section 5.3).
const PNG_CHUNK_OVERHEAD: usize = 3 * PNG_FIELD;

/// The chunk that starts a PNG file and the chunk that ends it.
const PNG_FIRST_CHUNK: &[u8] = b"IHDR";
const PNG_LAST_CHUNK: &[u8] = b"IEND";

/// The chunks that a picture may hold: the header, the palette and its transparency, the
/// image data and the end.
const PNG_CHUNKS: [&[u8]; 5] = [PNG_FIRST_CHUNK, b"PLTE", b"tRNS", b"IDAT", PNG_LAST_CHUNK];

/// Every name is kept.
fn keep_all(_name: &str) -> bool {
    true
}

/// Rust sources and manifests.
fn keep_sources(name: &str) -> bool {
    is_rust_source(name) || name == MANIFEST
}

/// A folder to walk, with the filter of its file names.
type Place<'a> = (&'a str, fn(&str) -> bool);

/// The sorted list of the fixed files and of the files below the folders `dirs` (each
/// with its filter), as paths with `/` relative to the root. A missing fixed file fails.
fn listed_files(root: &Path, fixed: &[&str], dirs: &[Place]) -> Vec<String> {
    let mut out: Vec<String> = fixed.iter().map(|f| f.to_string()).collect();
    for rel in &out {
        let path = root.join(rel);
        assert!(path.is_file(), "missing fixed file {}", path.display());
    }
    for (rel, keep) in dirs {
        walk(root, rel, *keep, &mut out);
    }
    out.sort();
    out
}

/// The files of rules G1 to G9. This file is left out.
fn file_set(root: &Path) -> Vec<String> {
    let dirs: [Place; 3] = [
        (ALL_FILES_DIR, keep_all),
        (GUIDE_DIR, keep_all),
        (CRATES_DIR, keep_sources),
    ];
    let mut out = listed_files(root, &FIXED_FILES, &dirs);
    out.retain(|rel| rel != GUARD_FILE);
    out
}

/// The files of rules G10 to G12. This file is read too.
fn wide_file_set(root: &Path) -> Vec<String> {
    let dirs = WIDE_DIRS.map(|rel| (rel, keep_all as fn(&str) -> bool));
    listed_files(root, &WIDE_FIXED_FILES, &dirs)
}

/// One finding: file, line number (from 1; 0 for a hit in the path), rule id and text
/// (the match; for G11 and G12 the length of the value).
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

/// Role and process words (whole words, case-insensitive, with an optional plural `s`).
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
const GITIGNORE_COMMENT_START: u8 = b'#';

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

/// Phrase from the list `PHRASES`.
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

/// End of the run of ASCII digits that starts at `i`.
fn digits_end(line: &[u8], i: usize) -> usize {
    line[i.min(line.len())..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count()
        + i
}

/// End of `X<digits>.<digits>` at `i`, where `X` is `letter`.
fn dotted_end(line: &[u8], i: usize, letter: u8) -> Option<usize> {
    if line[i] != letter {
        return None;
    }
    let a = digits_end(line, i + 1);
    let b = digits_end(line, a + 1);
    (a > i + 1 && line.get(a) == Some(&b'.') && b > a + 1).then_some(b)
}

/// Plan id: `WP` and digits, or `P`, digits, `.`, digits (whole token).
fn plan_id(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    if !edge_before(line, i) {
        return None;
    }
    let end = if line[i..].starts_with(b"WP") {
        let e = digits_end(line, i + 2);
        (e > i + 2).then_some(e)
    } else if line[i] == b'P' {
        dotted_end(line, i, b'P')
    } else {
        None
    };
    end.filter(|&e| edge_after(line, e))
}

/// A word (with optional plural `s`), one blank, then what `rest` accepts from the next
/// byte; `rest` returns the end of the id. The id ends at a word edge.
fn word_then(
    low: &[u8],
    i: usize,
    word: &str,
    rest: impl Fn(usize) -> Option<usize>,
) -> Option<usize> {
    if !edge_before(low, i) || !low[i..].starts_with(word.as_bytes()) {
        return None;
    }
    let mut e = i + word.len();
    if low.get(e) == Some(&b's') {
        e += 1;
    }
    if low.get(e) != Some(&b' ') {
        return None;
    }
    rest(e + 1).filter(|&end| edge_after(low, end))
}

/// Least number of digits of a comment id.
const COMMENT_ID_DIGITS: usize = 4;

/// Comment id: `comment` or `comments`, one blank, four or more digits.
fn comment_id(_line: &[u8], low: &[u8], i: usize) -> Option<usize> {
    word_then(low, i, "comment", |s| {
        let e = digits_end(low, s);
        (e >= s + COMMENT_ID_DIGITS).then_some(e)
    })
}

/// Question id: `question` or `questions`, one blank, `Q` and digits.
fn question_id(line: &[u8], low: &[u8], i: usize) -> Option<usize> {
    word_then(low, i, "question", |s| {
        let e = digits_end(line, s + 1);
        (line.get(s) == Some(&b'Q') && e > s + 1).then_some(e)
    })
}

/// Dotted id: `A`, digits, `.`, digits (whole token).
fn dotted_id(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    if !edge_before(line, i) {
        return None;
    }
    dotted_end(line, i, b'A').filter(|&e| edge_after(line, e))
}

/// The two forms of a task key with no dash.
const JOINED_KEY: [&[u8]; 2] = [b"RR", b"rr"];

/// Task key with no dash: `RR` or `rr` and a digit, after a byte that is no ASCII letter
/// or digit, so `_rr0` and `RR0` hit and `err0` does not.
fn joined_key(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    let edge = i == 0 || !line[i - 1].is_ascii_alphanumeric();
    let pair = JOINED_KEY.iter().find(|p| line[i..].starts_with(p))?;
    let start = i + pair.len();
    let digit = line.get(start).is_some_and(u8::is_ascii_digit);
    (edge && digit).then(|| digits_end(line, start))
}

/// Rule G13 reads the Rust sources below this folder.
const G13_DIR_PREFIX: &str = "crates/";

/// Rule G13 reads files with this ending.
const G13_EXTENSION: &str = ".rs";

/// The port map data file: one row for each C function, with the C file in a column.
const PORT_MAP_FILE: &str = "testdata/port-map/port-map.tsv";

/// Column of the port map data file that holds the path of the C file.
const PORT_MAP_COLUMN: &str = "c_file";

/// Separator of the columns of the port map data file.
const PORT_MAP_SEPARATOR: char = '\t';

/// Folders of the C source tree (rule G13, sub-pattern a).
const C_TREE_DIRS: [&str; 4] = ["src/", "app/", "test/", "lib/"];

/// Folder of the unit tests of the C package. A file `t_<name>.c` there is named by
/// tests as the source of their expected values, so it is no hit unless a line number
/// follows.
const C_UNIT_TEST_DIR: &str = "test/utest/";

/// Start and end of the name of a C unit test file.
const C_UNIT_TEST_START: &str = "t_";
const C_SOURCE_END: &str = ".c";

/// Last letters of a C source file or header file.
const C_FILE_LETTERS: &[u8] = b"ch";

/// Words that start a quoted C name (sub-pattern d).
const C_WORDS: [&str; 3] = ["C", "RTKLIB", "RTKLIB-EX"];

/// Programs of the package. A code span with one of these names is no hit (sub-pattern
/// d).
const PROGRAM_NAMES: [&str; 10] = [
    "convbin", "str2str", "rnx2rtkp", "rtkrcv", "pos2kml", "rtkpost", "rtknavi", "strsvr",
    "rtkconv", "rtkplot",
];

/// Start of the words that name a line of a C file: the letter C, the word `line` (or
/// `lines`) and a number (sub-pattern c).
const C_LINE_WORD: &str = "C line";

/// Backtick and colon: a line number after a code span start (sub-pattern c).
const SPAN_LINE: &str = "`:";

/// Pointer access of C (sub-pattern e).
const ARROW: &str = "->";

/// The C names of the port map: the base name of each file of column `c_file`, sorted,
/// without double entries. Fails when the file has no such column or no row.
fn parse_c_file_names(tsv: &str) -> Result<Vec<String>, String> {
    let mut lines = tsv.lines();
    let header = lines.next().ok_or("the port map file is empty")?;
    let column = header
        .split(PORT_MAP_SEPARATOR)
        .position(|name| name == PORT_MAP_COLUMN)
        .ok_or_else(|| format!("the port map file has no column {PORT_MAP_COLUMN}"))?;
    let mut names = BTreeSet::new();
    for line in lines {
        let path = line.split(PORT_MAP_SEPARATOR).nth(column).unwrap_or("");
        let base = path.rsplit('/').next().unwrap_or(path);
        if !base.is_empty() {
            names.insert(base.to_string());
        }
    }
    if names.is_empty() {
        return Err(format!(
            "the port map file has no row with a {PORT_MAP_COLUMN}"
        ));
    }
    Ok(names.into_iter().collect())
}

/// The header file name that the port map does not list. Joined at run time, so this
/// file holds no such name.
fn header_name() -> String {
    format!("{}{}", "rtklib", ".h")
}

/// Names of the C files for sub-pattern b: the port map base names and the header. Read
/// once. A missing file or column fails the test.
fn c_file_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let path = root().join(PORT_MAP_FILE);
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        let mut names = parse_c_file_names(&text).unwrap_or_else(|e| panic!("{e}"));
        names.push(header_name());
        names
    })
}

/// True when the byte before `i` cannot be part of a path: no letter, digit, `_`, `.`,
/// `/` or `-` (or `i` is the start).
fn path_edge_before(line: &[u8], i: usize) -> bool {
    i == 0 || !(is_word(line[i - 1]) || matches!(line[i - 1], b'.' | b'/' | b'-'))
}

/// True when a digit is at `i`.
fn digit_at(line: &[u8], i: usize) -> bool {
    line.get(i).is_some_and(u8::is_ascii_digit)
}

/// End of the name of a C unit test file `t_<lower case letters and digits>.c` at `i`.
fn unit_test_end(line: &[u8], i: usize) -> Option<usize> {
    let rest = line.get(i..)?;
    if !rest.starts_with(C_UNIT_TEST_START.as_bytes()) {
        return None;
    }
    let start = i + C_UNIT_TEST_START.len();
    let run = line[start..]
        .iter()
        .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        .count();
    let dot = start + run;
    (run > 0 && line[dot..].starts_with(C_SOURCE_END.as_bytes()))
        .then_some(dot + C_SOURCE_END.len())
}

/// Sub-pattern a: a path of the C tree (`src/`, `app/`, `test/` or `lib/` and a path
/// that ends with `.c` or `.h`), unless it is a unit test file with no line number.
fn c_path(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    if !path_edge_before(line, i) {
        return None;
    }
    let rest = &line[i..];
    let dir = C_TREE_DIRS
        .iter()
        .find(|d| rest.starts_with(d.as_bytes()))?;
    if rest.starts_with(C_UNIT_TEST_DIR.as_bytes())
        && let Some(end) = unit_test_end(line, i + C_UNIT_TEST_DIR.len())
        && edge_after(line, end)
        && !(line.get(end) == Some(&b':') && digit_at(line, end + 1))
    {
        return None;
    }
    let start = i + dir.len();
    let run_end = start
        + line[start..]
            .iter()
            .take_while(|&&b| is_word(b) || matches!(b, b'.' | b'/' | b'-'))
            .count();
    (start..run_end)
        .filter(|&k| line[k] == b'.' && line.get(k + 1).is_some_and(|b| C_FILE_LETTERS.contains(b)))
        .map(|k| k + 2)
        .rfind(|&end| edge_after(line, end))
}

/// Sub-pattern b: the name of a C file of the port map, or the header file, or the name
/// of a C unit test file with a line number (`t_<name>.c:12`).
fn c_name(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    if !path_edge_before(line, i) {
        return None;
    }
    let rest = &line[i..];
    let named = c_file_names()
        .iter()
        .filter(|n| rest.starts_with(n.as_bytes()) && edge_after(line, i + n.len()))
        .map(|n| i + n.len())
        .max();
    named.or_else(|| {
        let end = unit_test_end(line, i)?;
        (line.get(end) == Some(&b':') && digit_at(line, end + 1)).then_some(end + 2)
    })
}

/// Sub-pattern c: the words `C line` (or `C lines`) and a number, or a code span start
/// with a colon and a digit.
fn c_line(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    let rest = &line[i..];
    if rest.starts_with(SPAN_LINE.as_bytes()) && digit_at(line, i + SPAN_LINE.len()) {
        return Some(i + SPAN_LINE.len() + 1);
    }
    if !edge_before(line, i) || !rest.starts_with(C_LINE_WORD.as_bytes()) {
        return None;
    }
    let mut at = i + C_LINE_WORD.len();
    if line.get(at) == Some(&b's') {
        at += 1;
    }
    (line.get(at) == Some(&b' ') && digit_at(line, at + 1)).then_some(at + 2)
}

/// Sub-pattern d: `C`, `RTKLIB` or `RTKLIB-EX`, an optional colon, a blank, a backtick
/// and a name that starts with a letter or `_`, unless the span is the name of a
/// program.
fn c_code_span(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    if !edge_before(line, i) {
        return None;
    }
    let rest = &line[i..];
    C_WORDS.iter().find_map(|word| {
        let mut at = i + rest.strip_prefix(word.as_bytes()).map(|_| word.len())?;
        if line.get(at) == Some(&b':') {
            at += 1;
        }
        if !line[at.min(line.len())..].starts_with(b" `") {
            return None;
        }
        let name = at + 2;
        let program = PROGRAM_NAMES.iter().any(|p| {
            line[name.min(line.len())..].starts_with(p.as_bytes())
                && line.get(name + p.len()) == Some(&b'`')
        });
        let first = line.get(name)?;
        (!program && (first.is_ascii_alphabetic() || *first == b'_')).then_some(name + 1)
    })
}

/// Sub-pattern e: a pointer access of C, `->` between a name and a name.
fn c_arrow(line: &[u8], _low: &[u8], i: usize) -> Option<usize> {
    let before = is_word(line[i]) || line[i] == b']';
    let arrow = line[i + 1..].starts_with(ARROW.as_bytes());
    let after = line.get(i + 1 + ARROW.len())?;
    (before && arrow && (after.is_ascii_alphabetic() || *after == b'_'))
        .then_some(i + 2 + ARROW.len())
}

/// The sub-patterns of rule G13: id letter and matcher.
const G13_PARTS: [(char, Matcher); 5] = [
    ('a', c_path),
    ('b', c_name),
    ('c', c_line),
    ('d', c_code_span),
    ('e', c_arrow),
];

/// Rule G13: a place in the C source (any sub-pattern).
fn c_place(line: &[u8], low: &[u8], i: usize) -> Option<usize> {
    G13_PARTS
        .iter()
        .find_map(|(_, matcher)| matcher(line, low, i))
}

/// True when rule G13 reads the file `path`.
fn is_g13_path(path: &str) -> bool {
    path.starts_with(G13_DIR_PREFIX) && path.ends_with(G13_EXTENSION)
}

/// The rules in order: id and matcher.
const RULES: [(&str, Matcher); 10] = [
    ("G1", task_key),
    ("G2", role_word),
    ("G3", record_phrase),
    ("G4", local_name),
    ("G5", plan_id),
    ("G6", comment_id),
    ("G7", question_id),
    ("G8", dotted_id),
    ("G9", joined_key),
    ("G13", c_place),
];

/// Hits of one file text. Lines split at LF; one CR at the end of a line is dropped.
/// In `.gitignore` only comment lines are read.
fn scan_text(path: &str, text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (index, raw) in text.split('\n').enumerate() {
        // Same line text for LF and CR LF files. No hit changes: a CR is no word byte.
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if path == ".gitignore" && line.as_bytes().first() != Some(&GITIGNORE_COMMENT_START) {
            continue;
        }
        let low = line.to_ascii_lowercase();
        for (rule, matcher) in RULES {
            if rule == "G13" && !is_g13_path(path) {
                continue;
            }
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

/// What is wrong with the bytes of a PNG picture, or `None`. The CRC is not checked.
fn png_fault(bytes: &[u8]) -> Option<String> {
    if bytes.len() > PICTURE_LIMIT {
        return Some(format!("{} bytes, limit {PICTURE_LIMIT}", bytes.len()));
    }
    let Some(mut rest) = bytes.strip_prefix(&PNG_SIGNATURE) else {
        return Some("no PNG signature".to_string());
    };
    let cut = || Some("the file ends inside a chunk or before the end chunk".to_string());
    let mut first = true;
    loop {
        let (Some(length), Some(kind)) = (
            rest.first_chunk::<PNG_FIELD>(),
            rest.get(PNG_FIELD..2 * PNG_FIELD),
        ) else {
            return cut();
        };
        let size = usize::try_from(u32::from_be_bytes(*length))
            .ok()
            .and_then(|length| length.checked_add(PNG_CHUNK_OVERHEAD));
        let Some(after) = size.and_then(|size| rest.get(size..)) else {
            return cut();
        };
        let name = String::from_utf8_lossy(kind);
        if first && kind != PNG_FIRST_CHUNK {
            return Some(format!("first chunk is {name}, not the header"));
        }
        if !PNG_CHUNKS.contains(&kind) {
            return Some(format!("chunk {name} is not allowed"));
        }
        if kind == PNG_LAST_CHUNK {
            return (!after.is_empty()).then(|| format!("{} bytes after the end", after.len()));
        }
        first = false;
        rest = after;
    }
}

/// Hits of one file of rules G1 to G9, G13 and G14.
fn scan_file(path: &str, bytes: &[u8]) -> Vec<Hit> {
    if !path.starts_with(IMAGE_DIR_PREFIX) || path.ends_with(SVG_EXTENSION) {
        return scan_text(path, &String::from_utf8_lossy(bytes));
    }
    let fault = if path.ends_with(PNG_EXTENSION) {
        png_fault(bytes)
    } else {
        Some("not a .png or .svg file".to_string())
    };
    fault
        .map(|text| Hit {
            path: path.to_string(),
            line: 0,
            rule: "G14",
            text,
        })
        .into_iter()
        .collect()
}

/// Allowed hits: (path, rule id, exact number of hits). A pair passes only with exactly
/// that number, so an entry that is no longer needed fails the test. An entry holds no
/// text of a line. The two files of the port map tool hold C paths as test data.
const ALLOWED: &[(&str, &str, usize)] = &[
    ("crates/rtklib2/tests/port_map.rs", "G13", 4),
    ("crates/rtklib2/tests/port_map/tests.rs", "G13", 4),
];

/// Removes the hits of the pairs that `allowed` lists with the exact count. Returns the
/// rest and a message for each entry that is stale: its count is 0 or differs from the
/// real number of hits. The hits of a stale entry stay in the rest.
fn apply_allowed(hits: Vec<Hit>, allowed: &[(&str, &str, usize)]) -> (Vec<Hit>, Vec<String>) {
    let listed = |h: &Hit, path: &str, rule: &str| h.path == path && h.rule == rule;
    let mut stale = Vec::new();
    let mut passed = Vec::new();
    for &(path, rule, count) in allowed {
        let found = hits.iter().filter(|h| listed(h, path, rule)).count();
        if count > 0 && found == count {
            passed.push((path, rule));
        } else {
            stale.push(format!(
                "allow entry {path} {rule}: lists {count}, found {found}"
            ));
        }
    }
    let rest = hits
        .into_iter()
        .filter(|h| !passed.iter().any(|&(p, r)| listed(h, p, r)))
        .collect();
    (rest, stale)
}

/// The report lines: `path:line: rule match` of each hit, then the stale entries.
fn report(hits: Vec<Hit>, allowed: &[(&str, &str, usize)]) -> Vec<String> {
    let (rest, stale) = apply_allowed(hits, allowed);
    let mut lines: Vec<String> = rest
        .iter()
        .map(|h| format!("{}:{}: {} {}", h.path, h.line, h.rule, h.text))
        .collect();
    lines.extend(stale);
    lines
}

/// Cyrillic letters (U+0400 to U+052F).
const CYRILLIC: std::ops::RangeInclusive<char> = '\u{0400}'..='\u{052F}';

/// The word of rule G11.
const CREDENTIAL_WORD: &str = "Basic";

/// Least length of a credential run.
const CREDENTIAL_MIN: usize = 4;

/// End of the scheme of a URL (rule G12).
const URL_SCHEME_END: &str = "://";

/// Characters that end the user and host part of a URL in text (rule G12), with white
/// space.
const URL_STOPS: &str = "/\"'`[]{}<>\\,;()";

/// Made-up passwords in the user part of a URL in files in Git (rule G12). A change that
/// adds another made-up one adds it here.
const MADE_UP_PASSWORDS: [&str; 7] = ["p", "pw", "pass", "pw#1", "p:q", "p@ss:w@rd", "s3cr#3tPW"];

/// Byte between the word of rule G11 and its run: a space or a tab.
fn is_gap(b: u8) -> bool {
    matches!(b, b' ' | b'\t')
}

/// Character that ends the user and host part of a URL (rule G12).
fn is_url_stop(c: char) -> bool {
    c.is_whitespace() || URL_STOPS.contains(c)
}

/// Text of a G11 or G12 hit: the length of the value, never the value.
fn hidden(length: usize) -> String {
    format!("value not printed, {length} characters")
}

/// Byte of a base 64 run.
fn is_base64(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
}

/// What one file gave: hits, runs of the made-up credential, made-up URL passwords, and
/// whether it was read as text (valid UTF-8 and not a fuzzer input).
#[derive(Debug, Default)]
struct FileCheck {
    hits: Vec<Hit>,
    made_up_runs: usize,
    made_up_passwords: usize,
    text: bool,
}

/// Rules G10 to G12 on one file. G10 reads the path of every file, and the text of a
/// file that is valid UTF-8. G11 and G12 read every file outside the fuzzer inputs, a
/// file that is not valid UTF-8 through a lossy read. No rule reads the text of a fuzzer
/// input. A name hit has line 0.
fn check_file(path: &str, bytes: &[u8]) -> FileCheck {
    let mut check = FileCheck::default();
    let hit = |line: usize, rule: &'static str, text: String| Hit {
        path: path.to_string(),
        line,
        rule,
        text,
    };
    if let Some(letter) = path.chars().find(|c| CYRILLIC.contains(c)) {
        check.hits.push(hit(0, "G10", letter.to_string()));
    }
    if path.starts_with(&format!("{FUZZ_INPUT_DIR}/")) {
        return check;
    }
    check.text = std::str::from_utf8(bytes).is_ok();
    let text = String::from_utf8_lossy(bytes);
    for (index, line) in text.split('\n').enumerate() {
        let number = index + 1;
        if check.text
            && let Some(letter) = line.chars().find(|c| CYRILLIC.contains(c))
        {
            check.hits.push(hit(number, "G10", letter.to_string()));
        }
        for (at, _) in line.match_indices(CREDENTIAL_WORD) {
            let tail = &line.as_bytes()[at + CREDENTIAL_WORD.len()..];
            let gap = tail.iter().take_while(|&&b| is_gap(b)).count();
            if gap == 0 {
                continue;
            }
            let value = &tail[gap..];
            let run = value.iter().take_while(|&&b| is_base64(b)).count();
            if value[..run] == *MADE_UP_CREDENTIAL.as_bytes() {
                check.made_up_runs += 1;
            } else if run >= CREDENTIAL_MIN {
                check.hits.push(hit(number, "G11", hidden(run)));
            }
        }
        for (at, _) in line.match_indices(URL_SCHEME_END) {
            let tail = &line[at + URL_SCHEME_END.len()..];
            let part = &tail[..tail.find(is_url_stop).unwrap_or(tail.len())];
            let Some((user_part, _)) = part.rsplit_once('@') else {
                continue;
            };
            let Some((_, password)) = user_part.split_once(':') else {
                continue;
            };
            if password.is_empty() {
                continue;
            }
            if MADE_UP_PASSWORDS.contains(&password) {
                check.made_up_passwords += 1;
            } else {
                let length = password.chars().count();
                check.hits.push(hit(number, "G12", hidden(length)));
            }
        }
    }
    check
}

#[test]
fn tracked_files_hold_no_cyrillic_and_no_other_credential() {
    let root = root();
    let files = wide_file_set(&root);
    let (mut texts, mut runs, mut passwords) = (0, 0, 0);
    let mut hits = Vec::new();
    for rel in &files {
        let bytes = fs::read(root.join(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
        let check = check_file(rel, &bytes);
        texts += usize::from(check.text);
        runs += check.made_up_runs;
        passwords += check.made_up_passwords;
        hits.extend(check.hits);
    }
    println!(
        "public_text: {} files, {texts} read as text, {runs} made-up credential runs, \
         {passwords} made-up URL passwords",
        files.len()
    );
    let lines = report(hits, &[]);
    assert!(
        lines.is_empty(),
        "Cyrillic, credential or URL password in {} places:\n{}",
        lines.len(),
        lines.join("\n")
    );
}

#[test]
fn files_of_the_repository_hold_no_internal_text() {
    let root = root();
    let files = file_set(&root);
    println!("public_text: {} files", files.len());
    let mut hits = Vec::new();
    for rel in &files {
        let bytes = fs::read(root.join(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
        hits.extend(scan_file(rel, &bytes));
    }
    let lines = report(hits, ALLOWED);
    assert!(
        lines.is_empty(),
        "internal text in {} places:\n{}",
        lines.len(),
        lines.join("\n")
    );
}

/// Rule ids that `scan_text` finds in one made-up line.
fn rules_of(line: &str) -> Vec<&'static str> {
    scan_text("x.rs", line).iter().map(|h| h.rule).collect()
}

#[test]
fn each_rule_hits_its_made_up_line() {
    let cases = [
        ("RR-0", "G1"),
        ("Planners", "G2"),
        ("JIRA", "G2"),
        ("ticket", "G2"),
        ("Task Record", "G3"),
        ("slice S0", "G3"),
        ("design, section 0", "G3"),
        ("design section 0", "G3"),
        ("coordinator", "G2"),
        ("Implementers", "G2"),
        ("reviewer", "G2"),
        ("tester", "G2"),
        ("amendment", "G2"),
        ("Epic", "G2"),
        ("milestones", "G2"),
        ("docs/engineering", "G4"),
        ("docs/superpowers", "G4"),
        ("RTKLIB_REPORT", "G4"),
        ("AGENTS.md", "G4"),
        (".agents/", "G4"),
        ("comments 0000", "G6"),
        ("questions Q0", "G7"),
        ("see CLAUDE.md", "G4"),
        ("(WP0)", "G5"),
        ("(P0.0)", "G5"),
        ("comment 0000", "G6"),
        ("question Q0", "G7"),
        ("A0.0", "G8"),
        ("RR0", "G9"),
        ("set_rr0", "G9"),
    ];
    for (line, rule) in cases {
        assert_eq!(rules_of(line), vec![rule], "line {line:?}");
    }
}

#[test]
fn near_misses_give_no_hit() {
    let lines = [
        "RR-",
        "rr-0",
        "replanner",
        "slice shape",
        "design section of",
        "design, section of",
        "ticketsx",
        "xWP0",
        "WP0x",
        "xP0.0",
        "P0.0x",
        "comment 000",
        "xcomment 0000",
        "comment 0000x",
        "question q0",
        "xquestion Q0",
        "question Q0x",
        "xA0.0",
        "A0.0x",
        "Rr-0",
        "Receiver Operator",
        "operator",
        "epicycle",
        "slices",
        "design section",
        "the record",
        "ticketing",
        "WPA",
        "P1 and P2",
        "Q5 of the run",
        "comment 12",
        "A1",
        "version 2.5.1",
        "err0",
        "xRR0",
        "0rr0",
        "Rr0",
    ];
    for line in lines {
        assert!(rules_of(line).is_empty(), "line {line:?}");
    }
}

#[test]
fn hit_reports_line_and_matched_text() {
    let hits = scan_text("a.rs", "ok\nsee Planners now\r\nlast jira\r\n");
    let seen: Vec<(usize, &str)> = hits.iter().map(|h| (h.line, h.text.as_str())).collect();
    assert_eq!(seen, vec![(2, "Planners"), (3, "jira")]);
}

#[test]
fn ignore_file_reads_only_comment_lines() {
    let text = "CLAUDE.md\n# see CLAUDE.md\n";
    let hits = scan_text(".gitignore", text);
    assert_eq!(hits.iter().map(|h| h.line).collect::<Vec<_>>(), vec![2]);
    assert_eq!(scan_text("other", text).len(), 2);
}

#[test]
fn allow_entry_needs_the_exact_count() {
    let hit = |line| Hit {
        path: "a.rs".into(),
        line,
        rule: "G1",
        text: "RR-0".into(),
    };
    let hits = || vec![hit(1), hit(2)];
    assert!(report(hits(), &[("a.rs", "G1", 2)]).is_empty());
    for entry in [("a.rs", "G1", 1), ("a.rs", "G1", 3), ("a.rs", "G1", 0)] {
        let lines = report(hits(), &[entry]);
        assert_eq!(lines.len(), 3, "{entry:?}");
        assert!(lines[0].starts_with("a.rs:1: G1 "), "{entry:?}");
        assert!(lines[2].starts_with("allow entry a.rs G1:"), "{entry:?}");
    }
    assert_eq!(report(hits(), &[("b.rs", "G1", 1)]).len(), 3);
    assert_eq!(report(hits(), &[("b.rs", "G1", 0)]).len(), 3);
    assert_eq!(report(hits(), &[]).len(), 2);
}

#[test]
fn file_set_is_sorted_and_leaves_out_this_file() {
    let files = file_set(&root());
    assert!(files.windows(2).all(|w| w[0] < w[1]));
    assert!(!files.iter().any(|f| f == GUARD_FILE));
    assert!(files.iter().all(|f| !f.contains('\\')));
    for wanted in [
        "README.md",
        "Cargo.toml",
        ".gitignore",
        "testdata/reference/commands.txt",
        "testdata/port-map/port-map.tsv",
        "testdata/coverage/floors.tsv",
        ".github/workflows/ci.yml",
        "guide/library.md",
        "crates/rtklib2/Cargo.toml",
        "crates/rtklib2/tests/pipeline.rs",
    ] {
        assert!(files.iter().any(|f| f == wanted), "{wanted}");
    }
}

/// Removes a folder when dropped, also when the test panics. A failed remove is ignored.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn walk_skips_build_output_folders() {
    let base = std::env::temp_dir().join(format!("public_text_walk_{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let _cleanup = RemoveOnDrop(base.clone());
    for dir in ["part/target/deep", "part/targets", "part/src"] {
        fs::create_dir_all(base.join(dir)).expect("make folder");
    }
    for file in [
        "part/target/deep/a.rs",
        "part/target/b.rs",
        "part/src/c.rs",
        "part/targets/e.rs",
        "part/d.txt",
    ] {
        fs::write(base.join(file), "x").expect("make file");
    }
    let mut out = Vec::new();
    walk(&base, "part", keep_sources, &mut out);
    out.sort();
    assert_eq!(out, ["part/src/c.rs", "part/targets/e.rs"]);
}

/// A Cyrillic letter made at run time, so this file holds none.
fn cyrillic() -> char {
    char::from_u32(0x0416).expect("valid scalar value")
}

/// The word of rule G11, joined from two parts so this file holds no such text.
fn credential_word() -> String {
    format!("{}{}", "Bas", "ic ")
}

/// A made-up header value: the word, then `token`.
fn credential_line(token: &str) -> String {
    format!("Authorization: {}{token}", credential_word())
}

/// A made-up URL with `password` in its user part. The scheme end is joined at run
/// time, so this file holds no such URL.
fn url_line(password: &str) -> String {
    format!("ntrip:/{}user:{password}@host:2101/MNT", "/")
}

/// Line and rule id of each hit of `check_file` on one made-up file.
fn rules_of_file(path: &str, bytes: &[u8]) -> Vec<(usize, &'static str)> {
    check_file(path, bytes)
        .hits
        .iter()
        .map(|h| (h.line, h.rule))
        .collect()
}

#[test]
fn cyrillic_letter_in_text_is_a_hit() {
    let text = format!("ok\nword {}\n", cyrillic());
    assert_eq!(rules_of_file("a.txt", text.as_bytes()), [(2, "G10")]);
    for code in [0x0400, 0x052F] {
        let letter = char::from_u32(code).expect("valid scalar value");
        let text = format!("{letter}\n");
        assert_eq!(
            rules_of_file("a.txt", text.as_bytes()),
            [(1, "G10")],
            "{code:#X}"
        );
    }
    for code in [0x03FF, 0x0530] {
        let letter = char::from_u32(code).expect("valid scalar value");
        let text = format!("{letter}\n");
        assert!(
            rules_of_file("a.txt", text.as_bytes()).is_empty(),
            "{code:#X}"
        );
    }
}

#[test]
fn cyrillic_in_file_name_is_a_hit() {
    let path = format!("crates/x/{}.rs", cyrillic());
    assert_eq!(rules_of_file(&path, b"fn a() {}"), [(0, "G10")]);
    let folder = format!("crates/{}/a.rs", cyrillic());
    assert_eq!(rules_of_file(&folder, b"fn a() {}"), [(0, "G10")]);
    let fuzz = format!("{FUZZ_INPUT_DIR}/{}.bin", cyrillic());
    assert_eq!(rules_of_file(&fuzz, b"x"), [(0, "G10")]);
    let binary = format!("testdata/{}.ubx", cyrillic());
    assert_eq!(rules_of_file(&binary, &[0xFF]), [(0, "G10")]);
}

#[test]
fn other_credential_is_a_hit() {
    let text = credential_line("QUJDRA==");
    let check = check_file("a.txt", text.as_bytes());
    assert_eq!(check.hits.len(), 1);
    assert_eq!((check.hits[0].line, check.hits[0].rule), (1, "G11"));
    assert_eq!(check.hits[0].text, "value not printed, 8 characters");
    assert_eq!(check.made_up_runs, 0);
    let spaced = format!("{}\t \tQUJDRA==", CREDENTIAL_WORD);
    assert_eq!(rules_of_file("a.txt", spaced.as_bytes()), [(1, "G11")]);
    let joined = format!("{CREDENTIAL_WORD}QUJDRA==");
    assert!(rules_of_file("a.txt", joined.as_bytes()).is_empty());
    let four = credential_line("abcd");
    assert_eq!(rules_of_file("a.txt", four.as_bytes()), [(1, "G11")]);
    let short = credential_line("abc");
    assert!(rules_of_file("a.txt", short.as_bytes()).is_empty());
}

#[test]
fn made_up_credential_is_no_hit() {
    let text = credential_line(MADE_UP_CREDENTIAL);
    let check = check_file("a.txt", text.as_bytes());
    assert!(check.hits.is_empty());
    assert_eq!(check.made_up_runs, 1);
    let longer = credential_line(&format!("{MADE_UP_CREDENTIAL}x"));
    assert_eq!(rules_of_file("a.txt", longer.as_bytes()), [(1, "G11")]);
}

#[test]
fn text_that_is_not_utf8_is_read_for_credentials_only() {
    let mut bytes = vec![0x00];
    bytes.extend(cyrillic().to_string().as_bytes());
    bytes.extend(credential_line("QUJDRA==").as_bytes());
    bytes.extend(format!(" {}", url_line("abcd")).as_bytes());
    bytes.push(0xFF);
    let check = check_file("a.bin", &bytes);
    let seen: Vec<_> = check.hits.iter().map(|h| (h.line, h.rule)).collect();
    assert_eq!(seen, [(1, "G11"), (1, "G12")]);
    assert!(!check.text);
}

#[test]
fn credential_hit_prints_no_value() {
    let text = format!("{}\n{}", credential_line("QUJDRA=="), url_line("Zq9w"));
    let hits = check_file("a.txt", text.as_bytes()).hits;
    let lines = report(hits, &[]);
    assert_eq!(
        lines,
        [
            "a.txt:1: G11 value not printed, 8 characters",
            "a.txt:2: G12 value not printed, 4 characters"
        ]
    );
    assert!(
        lines
            .iter()
            .all(|l| !l.contains("QUJDRA==") && !l.contains("Zq9w"))
    );
}

#[test]
fn fuzz_input_text_is_skipped() {
    let text = format!(
        "{}{} {}",
        cyrillic(),
        credential_line("QUJDRA=="),
        url_line("abcd")
    );
    let inside = format!("{FUZZ_INPUT_DIR}/a.txt");
    assert!(check_file(&inside, text.as_bytes()).hits.is_empty());
    let outside = format!("{FUZZ_INPUT_DIR}x/a.txt");
    assert_eq!(check_file(&outside, text.as_bytes()).hits.len(), 3);
}

#[test]
fn wide_file_set_reads_each_source() {
    let files = wide_file_set(&root());
    assert!(files.windows(2).all(|w| w[0] < w[1]));
    for wanted in [
        "README.md",
        "LICENSE",
        "Cargo.toml",
        "Cargo.lock",
        ".gitignore",
        ".gitattributes",
        ".github/workflows/ci.yml",
        "guide/library.md",
        "crates/rtklib2/Cargo.toml",
        "crates/rtklib2/tests/pipeline.rs",
        "crates/rtklib2/tests/public_text.rs",
        "testdata/reference/commands.txt",
        "testdata/raw/ubx_20080526.ubx",
    ] {
        assert!(files.iter().any(|f| f == wanted), "{wanted}");
    }
}

#[test]
fn walk_skips_fuzz_output_folders_by_exact_path() {
    let name = format!("public_text_fuzz_{}", std::process::id());
    let base = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&base);
    let _cleanup = RemoveOnDrop(base.clone());
    for file in [
        "crates/rtklib2-fuzz/corpus/a.rs",
        "crates/rtklib2-fuzz/artifacts/b.rs",
        "crates/rtklib2-fuzz/coverage/c.rs",
        "crates/rtklib2-fuzz/src/d.rs",
        "crates/other/corpus/e.rs",
    ] {
        let path = base.join(file);
        fs::create_dir_all(path.parent().expect("parent")).expect("make folder");
        fs::write(path, "x").expect("make file");
    }
    let mut out = Vec::new();
    walk(&base, CRATES_DIR, keep_sources, &mut out);
    out.sort();
    assert_eq!(
        out,
        ["crates/other/corpus/e.rs", "crates/rtklib2-fuzz/src/d.rs"]
    );
}

#[test]
fn url_password_is_a_hit() {
    let text = url_line("abcd");
    let check = check_file("a.txt", text.as_bytes());
    assert_eq!(check.hits.len(), 1);
    assert_eq!((check.hits[0].line, check.hits[0].rule), (1, "G12"));
    assert_eq!(check.hits[0].text, "value not printed, 4 characters");
    assert_eq!(check.made_up_passwords, 0);
    let text = url_line("ab:c@d");
    let check = check_file("a.txt", text.as_bytes());
    assert_eq!(check.hits.len(), 1);
    assert_eq!(check.hits[0].text, "value not printed, 6 characters");
}

#[test]
fn made_up_url_password_is_no_hit() {
    for password in MADE_UP_PASSWORDS {
        let text = url_line(password);
        let check = check_file("a.txt", text.as_bytes());
        assert!(check.hits.is_empty(), "{password}");
        assert_eq!(check.made_up_passwords, 1, "{password}");
    }
}

#[test]
fn url_without_password_is_no_hit() {
    let end = format!(":/{}", "/");
    let texts = [
        format!("ntrip{end}user@host/MNT"),
        format!("ntrip{end}user:@host/MNT"),
        url_line("{PASSWORD}"),
        format!("ntrip{end} user:abcd@host/MNT"),
        format!("ntrip{end}host/user:abcd@x"),
    ];
    for text in texts {
        let check = check_file("a.txt", text.as_bytes());
        assert!(check.hits.is_empty(), "{text}");
        assert_eq!(check.made_up_passwords, 0, "{text}");
    }
}

/// Marker inside a made-up line of rule G13. It breaks the text so that this file holds
/// no hit of its own; `made_up` removes it.
const BREAK: char = '~';

/// A made-up line of rule G13 as it is meant to be read.
fn made_up(line: &str) -> String {
    line.replace(BREAK, "")
}

/// Letters of the sub-patterns of rule G13 that match somewhere in `line`.
fn parts_of(line: &str) -> String {
    let (bytes, low) = (line.as_bytes(), line.to_ascii_lowercase());
    G13_PARTS
        .iter()
        .filter(|(_, matcher)| {
            (0..bytes.len()).any(|i| matcher(bytes, low.as_bytes(), i).is_some())
        })
        .map(|(id, _)| *id)
        .collect()
}

/// True when the whole walk of rule G13 reports `line` as a hit in a library source.
fn g13_hit(line: &str) -> bool {
    scan_text("crates/x/src/a.rs", line)
        .iter()
        .any(|h| h.rule == "G13")
}

/// Lines that must hit, with the letters of the sub-patterns that match.
const G13_HITS: [(&str, &str); 17] = [
    ("// C~: `sr~c/rtkcmn.c:3678-3681`", "ad"),
    ("/// (`ap~p/consapp/str2str/str2str.c` lines 76-77).", "a"),
    ("// The other direction, rtkcm~n.c:1950; round trip.", "b"),
    ("/// C~ line 3118: x", "c"),
    ("/// C~ lines 3118-3120: x", "c"),
    ("/// is `str-~>tstart` (`~:1357`), the", "ce"),
    ("/// C~ `decode_msm4`: full pseudorange", "d"),
    ("/// C~: `tgd[0]`.", "d"),
    ("/// The base position (C~ `rtk-~>rb`).", "de"),
    ("/// From RTKLIB~ `satno2id`.", "d"),
    ("/// From RTKLIB-EX~: `_name`.", "d"),
    ("/// (te~st/utest/t_time.c:17)", "a"),
    ("/// t_~atmos.c:9-58 utest1", "b"),
    ("// SYS_GPS, `sr~c/rtklib.h:130`", "a"),
    ("/// see `rtkli~b.h`", "b"),
    ("        let x = y; // sr~c/sbas.c:916-918", "a"),
    ("/// a~[1]-~>b and a~_b-~>_c", "e"),
];

/// Lines that must not hit.
const G13_MISSES: [&str; 20] = [
    "/// `net/core/sock.c` lines 453-454 of Linux 6.12",
    "/// C/N0 40 dB-Hz",
    "/// the whole stored C `.pos` text",
    "/// C `-GALFNAV` skips I/NAV",
    "/// C `convbin` writes the file",
    r#"    println!("C 1020 frames with ln 1: {c_ln}");"#,
    "/// `fn read(&mut self) -> Result<usize>`",
    "/// a -> b",
    "/// see `src/lib.rs` and `crate::rinex`",
    "/// RTKLIB-EX 2.5.1 at commit 62d4677",
    "// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.",
    "/// `obs.rs`, `lib.rs`",
    "/// The C program `rnx2rtkp` of RTKLIB-EX",
    "/// header line 8 of the `.pos` file",
    "/// Expected: RTKLIB-EX unit test `utest1` of `t_atmos.c`.",
    "// Source: test/utest/t_atmos.c, utest3.",
    "/// rows of `t_coord.c`",
    "/// the C library `crates/x/src/a.rs` and `x-y`",
    "/// a-b, a->, ->b and a - >b",
    "/// ABC `x`, Cx `y`, RTKLIB-E `z`",
];

#[test]
fn g13_hits_each_made_up_place() {
    for (line, parts) in G13_HITS {
        let text = made_up(line);
        assert_eq!(parts_of(&text), parts, "G13 sub-patterns of {text:?}");
        assert!(g13_hit(&text), "G13 hit of {text:?}");
    }
}

#[test]
fn g13_ignores_plain_text() {
    for line in G13_MISSES {
        assert!(parts_of(line).is_empty(), "G13 parts of {line:?}");
        assert!(!g13_hit(line), "G13 hit of {line:?}");
    }
}

#[test]
fn g13_reads_only_rust_sources_of_the_crates() {
    let text = made_up("// C~: `sr~c/rtkcmn.c:1`");
    for (path, hit) in [
        ("crates/x/src/a.rs", true),
        ("crates/rtklib2/tests/a/b.rs", true),
        ("crates/x/Cargo.toml", false),
        ("crates/x/src/a.rs.txt", false),
        ("guide/a.rs", false),
        ("testdata/port-map/port-map.tsv", false),
        ("README.md", false),
    ] {
        let found = scan_text(path, &text).iter().any(|h| h.rule == "G13");
        assert_eq!(found, hit, "{path}");
    }
}

#[test]
fn g13_hit_prints_file_line_and_rule() {
    let text = format!("ok\n{}\n", made_up("// C~ line 7"));
    let hits = scan_text("crates/x/src/a.rs", &text);
    let lines = report(hits, &[]);
    let expected = format!("crates/x/src/a.rs:2: G13 {}", made_up("C~ line 7"));
    assert_eq!(lines, [expected]);
}

#[test]
fn g13_names_come_from_the_port_map_file() {
    let names = c_file_names();
    for wanted in ["rtkcm~n.c", "ublox~.c", "str2~str.c"] {
        let wanted = made_up(wanted);
        assert!(names.contains(&wanted), "{wanted}");
    }
    assert!(names.iter().any(|n| *n == header_name()));
    assert!(names.iter().all(|n| !n.contains('/') && !n.is_empty()));
}

#[test]
fn g13_names_need_the_column_and_a_row() {
    let ok = "a\tc_file\nx\tsrc/dir/a.c\ny\tb.c\nz\tsrc/dir/a.c\n";
    assert_eq!(
        parse_c_file_names(ok),
        Ok(vec!["a.c".to_string(), "b.c".to_string()])
    );
    assert!(parse_c_file_names("").is_err());
    assert!(parse_c_file_names("a\tb\nx\ty\n").is_err());
    assert!(parse_c_file_names("a\tc_file\n").is_err());
    assert!(parse_c_file_names("a\tc_file\nx\n").is_err());
}

#[test]
fn g13_edges_of_a_path_and_a_name() {
    let miss = [
        "x.src/a.c",
        "my-src/a.c",
        "/src/a.c",
        "see src/a.rs",
        "src/a.cc",
        "src/a.c_",
        "xt_a.c:1",
        "see rtkcmn~.cc",
        "see xrtkcmn~.c",
    ];
    for line in miss {
        assert!(!g13_hit(&made_up(line)), "{line}");
    }
    for line in ["(sr~c/a.c)", "sr~c/a.h.", "sr~c/dir-a/b.c:5", "t_~a1.c:1"] {
        assert!(g13_hit(&made_up(line)), "{line}");
    }
}

#[test]
fn this_file_holds_no_place_in_the_c_source() {
    let text = fs::read_to_string(root().join(GUARD_FILE)).expect("read this file");
    let lines: Vec<String> = scan_text("crates/rtklib2/tests/public_text.rs", &text)
        .iter()
        .filter(|h| h.rule == "G13")
        .map(|h| format!("{}: {}", h.line, h.text))
        .collect();
    assert!(lines.is_empty(), "{}", lines.join("\n"));
}

#[test]
fn g13_reads_bytes_next_to_non_ascii_text() {
    let letter = char::from_u32(0xE9).expect("valid scalar value");
    for (line, parts) in [
        (format!("/// {letter}{}", made_up("C~ line 5")), "c"),
        (format!("/// {letter}{}", made_up("C~ `x`")), "d"),
        (format!("/// {letter}{}", made_up("sr~c/a.c")), "a"),
    ] {
        assert_eq!(parts_of(&line), parts, "{line:?}");
        assert!(g13_hit(&line), "{line:?}");
    }
}

/// A made-up PNG chunk: length, type, data and four bytes of CRC.
fn chunk(kind: &str, data: &[u8]) -> Vec<u8> {
    let length = u32::try_from(data.len()).expect("small chunk");
    let mut out = length.to_be_bytes().to_vec();
    out.extend(kind.as_bytes());
    out.extend(data);
    out.extend([0; PNG_FIELD]);
    out
}

/// A made-up PNG file with these chunks between the header and the end.
fn picture(middle: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = PNG_SIGNATURE.to_vec();
    out.extend(chunk("IHDR", &[0; 13]));
    for (kind, data) in middle {
        out.extend(chunk(kind, data));
    }
    out.extend(chunk("IEND", &[]));
    out
}

/// The G14 hit of a made-up file of the picture folder, or nothing.
fn picture_hit(name: &str, bytes: &[u8]) -> Option<String> {
    let hits = scan_file(&format!("{IMAGE_DIR_PREFIX}{name}"), bytes);
    assert!(hits.iter().all(|h| h.rule == "G14" && h.line == 0));
    hits.into_iter().next().map(|h| h.text)
}

#[test]
fn whole_picture_gives_no_hit() {
    let file = picture(&[("PLTE", &[1, 2, 3]), ("tRNS", &[0]), ("IDAT", b"RR-0")]);
    assert_eq!(picture_hit("a.png", &file), None);
}

#[test]
fn other_chunk_is_a_hit() {
    let file = picture(&[("IDAT", &[0]), ("tEXt", b"note")]);
    assert_eq!(
        picture_hit("a.png", &file).as_deref(),
        Some("chunk tEXt is not allowed")
    );
    let mut late = PNG_SIGNATURE.to_vec();
    late.extend(chunk("IDAT", &[0]));
    late.extend(chunk("IEND", &[]));
    assert_eq!(
        picture_hit("a.png", &late).as_deref(),
        Some("first chunk is IDAT, not the header")
    );
}

#[test]
fn bytes_after_the_end_are_a_hit() {
    let mut file = picture(&[("IDAT", &[0])]);
    file.push(0);
    assert_eq!(
        picture_hit("a.png", &file).as_deref(),
        Some("1 bytes after the end")
    );
}

#[test]
fn cut_picture_is_a_hit() {
    let file = picture(&[("IDAT", &[0; 8])]);
    let cut = Some("the file ends inside a chunk or before the end chunk");
    for length in PNG_SIGNATURE.len()..file.len() {
        assert_eq!(
            picture_hit("a.png", &file[..length]).as_deref(),
            cut,
            "{length}"
        );
    }
    let mut long = PNG_SIGNATURE.to_vec();
    long.extend(u32::MAX.to_be_bytes());
    long.extend(PNG_FIRST_CHUNK);
    assert_eq!(picture_hit("a.png", &long).as_deref(), cut);
    assert_eq!(
        picture_hit("a.png", b"GIF89a").as_deref(),
        Some("no PNG signature")
    );
}

#[test]
fn large_picture_is_a_hit() {
    let data = vec![0; PICTURE_LIMIT - picture(&[("IDAT", &[])]).len()];
    assert_eq!(picture_hit("a.png", &picture(&[("IDAT", &data)])), None);
    let mut more = data;
    more.push(0);
    let text = picture_hit("a.png", &picture(&[("IDAT", &more)]));
    assert_eq!(text.as_deref(), Some("600001 bytes, limit 600000"));
}

#[test]
fn picture_folder_takes_png_and_svg_only() {
    let file = picture(&[("IDAT", &[0])]);
    for name in ["a.jpg", "a.PNG", "a", "notes.md"] {
        let text = picture_hit(name, &file);
        assert_eq!(text.as_deref(), Some("not a .png or .svg file"), "{name}");
    }
    let svg = scan_file("guide/images/a.svg", b"<svg>RR-0</svg>");
    assert_eq!(svg.iter().map(|h| h.rule).collect::<Vec<_>>(), ["G1"]);
    let page = scan_file("guide/a.png", b"RR-0");
    assert_eq!(page.iter().map(|h| h.rule).collect::<Vec<_>>(), ["G1"]);
}
