//! The port map: the data file `testdata/port-map/port-map.tsv` lists every C function
//! of the reference (RTKLIB-EX v2.5.1, commit 62d4677) with its status in this port.
//! This test checks the data file (rules PM-D1 to PM-D7 and PM-D11 of task RR-237 and PM-D12
//! of task RR-238) and makes
//! the block of `README.md` (a table of the public C API) from it. It fails when the
//! stored `README.md` differs.
//!
//! Make the block again with
//! `RTKLIB2_UPDATE_PORT_MAP=1 cargo test -p rtklib2 --test port_map`.
//!
//! Sources of the constants: "RR-153, section 2" is the study of the C functions of
//! epic RR-153; "RR-237" is the task record of this test, "A6" its sixth amendment.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;

// ---------------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------------

/// The variable that switches the test to the mode that writes the files (RR-237, D3).
const UPDATE_VARIABLE: &str = "RTKLIB2_UPDATE_PORT_MAP";
/// The command that makes the files again (RR-237, D3).
const UPDATE_COMMAND: &str = "RTKLIB2_UPDATE_PORT_MAP=1 cargo test -p rtklib2 --test port_map";

/// Number of rows of the data file (RR-153, section 2).
const EXPECTED_ROWS: usize = 1729;
/// Number of distinct C files of the data file (RR-153, section 2).
const EXPECTED_C_FILES: usize = 69;

/// The column names of the data file, in order (RR-237, D4).
const HEADER: [&str; 11] = [
    "c_file", "line", "function", "area", "status", "issue", "question", "rust", "check", "note",
    "api",
];
const COL_C_FILE: usize = 0;
const COL_LINE: usize = 1;
const COL_FUNCTION: usize = 2;
const COL_AREA: usize = 3;
const COL_STATUS: usize = 4;
const COL_ISSUE: usize = 5;
const COL_QUESTION: usize = 6;
const COL_RUST: usize = 7;
const COL_CHECK: usize = 8;
const COL_NOTE: usize = 9;
const COL_API: usize = 10;
/// The value of column `api` for a public row (RR-237, A6, PM-D11).
const API_YES: &str = "yes";
/// Number of public rows: the functions that `src/rtklib.h` declares with `EXPORT` (RR-237, A6,
/// PM-U1; made by `pub_rows.py` at the reference commit).
const PUBLIC_API_ROWS: usize = 334;
/// Only a row of a C file under this folder can be public (RR-237, A6, PM-D11).
const PUBLIC_SRC_PREFIX: &str = "src/";

const STATUS_DONE: &str = "Done";
const STATUS_PARTLY: &str = "Partly";
const STATUS_PLANNED: &str = "Planned";
const STATUS_NEW: &str = "New";
const STATUS_OUT: &str = "Out";
const STATUSES: [&str; 5] = [
    STATUS_DONE,
    STATUS_PARTLY,
    STATUS_PLANNED,
    STATUS_NEW,
    STATUS_OUT,
];

/// The words that a `Partly` row without a test must have in its note (RR-237, PM-D5).
const NO_TEST_WORDS: &str = "no test checks it against C";
/// The start of a value in the column `question` (RR-237, part 2, 2.4).
const QUESTION_PREFIX: &str = "RR-153 Q";
/// The three note starts of a left-out row, each with its reason for the README (RR-238, D1,
/// PM-D12, PM-U5; reasons of `Out` rows: RR-153, section 2; `stub in C:` also RR-237, PM-N1).
const LEFT_OUT_CLASSES: [(&str, &str); 3] = [
    (
        "replaced by Rust means:",
        "Rust or its standard library replaces it, for example `Drop`, `Vec`, `Mutex`",
    ),
    ("dead code in C:", "C build does not use it"),
    ("stub in C:", "C has only a stub"),
];
/// Number of left-out public rows (RR-238, PM-D12; planner script `counted.py` of the record).
const LEFT_OUT_ROWS: usize = 35;
/// The longest area name (RR-237, area length limit of the data file, PM-D4).
const AREA_LENGTH_LIMIT: usize = 32;

/// The four library crates whose code and tests a row may name (RR-237, PM-D6, PM-D7).
const LIBRARY_CRATES: [&str; 4] = [
    "rtklib2",
    "rtklib2-core",
    "rtklib2-formats",
    "rtklib2-stream",
];
/// Folder of the local-only tests that need receiver logs (RR-237, part 2, 2.5 c).
const LOCAL_TEST_PREFIX: &str = "crates/rtklib2-formats/tests/";
/// Name start of a test that needs receiver logs.
const LOCAL_TEST_NAME: &str = "local_";
/// Start of a comment in Rust code.
const COMMENT_START: &str = "//";
/// Parts of a library crate that a path may name (RR-237, PM-D6, PM-D7).
const SRC_PART: &str = "src";
const TESTS_PART: &str = "tests";
/// The attribute lines that PM-D7 looks for.
const TEST_ATTRIBUTE: &str = "#[test]";
const IGNORE_ATTRIBUTE: &str = "#[ignore";
/// Words that define a Rust item (RR-237, PM-D6).
const ITEM_KEYWORDS: [&str; 8] = [
    "fn", "struct", "enum", "const", "static", "type", "trait", "mod",
];

const DATA_FILE: &str = "testdata/port-map/port-map.tsv";
const README_FILE: &str = "README.md";
const README_BEGIN: &str = "<!-- port-map:begin -->";
const README_END: &str = "<!-- port-map:end -->";
const README_STATUS_HEADING: &str = "## Status";
/// Line (counted from 1) of the Status heading; lines 1 to 6 are the start of the README (PM-R1).
const README_STATUS_LINE: usize = 7;
/// The heading that follows the block (PM-R1).
const README_NEXT_HEADING: &str = "## Checks against the C program";
/// Summary line of the folded status text (RR-237, A6.4, PM-R2).
const README_SUMMARY: &str = "<summary>Status meaning</summary>";
/// Folded block tags (RR-237, A3.2, PM-R2).
const README_DETAILS_OPEN: &str = "<details>";
const README_DETAILS_CLOSE: &str = "</details>";
/// Last paragraphs of the folded text (RR-237, A6.4, PM-R2).
const README_ISSUE_TEXT: &str = "Column `issue`: owner of the row's work in project tracker (not public): a task, or the epic of the port when no task owns it yet. A check covers data and options of its test, not every input of the function.";
const README_CRATE_DOC_TEXT: &str =
    "Crate doc of `rtklib2` (`crates/rtklib2/src/lib.rs`) says what the library does today.";
/// Wrap width of the README block (RR-237, A6.4, PM-R5).
const README_WRAP: usize = 88;

/// Squares of a bar (RR-237, A6, PM-U3).
const BAR_CELLS: usize = 10;
/// The three squares of the table: ported, partly, not yet (RR-237, A6, PM-U4). They are the
/// only characters outside ASCII in `README.md`.
const SQUARE_PORTED: char = '\u{1F7E9}';
const SQUARE_PARTLY: char = '\u{1F7E8}';
const SQUARE_NOT_YET: char = '\u{2B1C}';
/// Number of statuses that the table shows (RR-237, A6, PM-U2).
const SHOWN_STATUSES: usize = 3;
/// The table head, the align line and the name of the row of all areas (RR-237, A6.3).
const TABLE_HEADER: &str = "| Area | Status | ported | partly | not yet | total |";
const TABLE_ALIGN: &str = "|:---|:---|---:|---:|---:|---:|";
const TABLE_ALL_NAME: &str = "**All**";
/// The first words of the open paragraph of the block (RR-237, A6, PM-R1).
const README_OPEN_START: &str = "Table counts public C API of RTKLIB-EX v2.5.1 ";
/// The open paragraph of the block (RR-238, PM-U5); `{counted}`, `{public}`, `{left_out}`,
/// `{all}` and `{data_file}` are filled in.
const README_OPEN_TEMPLATE: &str = "Table counts public C API of RTKLIB-EX v2.5.1 (commit 62d4677): {counted} of {public} functions of `src/rtklib.h`. Left out {left_out}: Rust or its standard library replaces them, or they are dead code or stubs in C. All {all} C functions: `{data_file}`.";
/// The legend line of the block (RR-237, A6.4); `{ported}`, `{partly}`, `{not_yet}` are the
/// three squares and `{cells}` is the number of squares of a bar.
const README_LEGEND_TEMPLATE: &str =
    "{ported} ported, {partly} partly, {not_yet} not yet. Bar: {cells} squares per row.";
/// The open text of the block (paragraph and legend) has at most this many lines (PM-R5).
const README_OPEN_LINES_MAX: usize = 4;

// ---------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Row {
    c_file: String,
    line: u32,
    function: String,
    area: String,
    status: String,
    issue: String,
    question: String,
    rust: String,
    check: String,
    note: String,
    api: String,
}

impl Row {
    fn is_public(&self) -> bool {
        self.api == API_YES
    }

    fn id(&self) -> String {
        format!("{}:{} {}", self.c_file, self.line, self.function)
    }

    /// Public, `Out`, and the note starts with a start of `LEFT_OUT_CLASSES` (RR-238, D1).
    fn is_left_out(&self) -> bool {
        self.is_public() && self.status == STATUS_OUT && left_out_class(&self.note).is_some()
    }

    /// Public and not left out (RR-238, PM-U5).
    fn is_counted(&self) -> bool {
        self.is_public() && !self.is_left_out()
    }
}

/// Index in `LEFT_OUT_CLASSES` of the first start that `note` starts with (RR-238, D1).
fn left_out_class(note: &str) -> Option<usize> {
    LEFT_OUT_CLASSES
        .iter()
        .position(|(start, _)| note.starts_with(start))
}

/// Counts of the three statuses that the README shows (RR-237, A6, PM-U2): `Done` is ported,
/// `Partly` is partly, `Planned`, `New` and `Out` are not yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    ported: u32,
    partly: u32,
    not_yet: u32,
}

impl Counts {
    fn total(&self) -> u32 {
        self.ported + self.partly + self.not_yet
    }

    fn add(&mut self, status: &str) {
        match status {
            STATUS_DONE => self.ported += 1,
            STATUS_PARTLY => self.partly += 1,
            STATUS_PLANNED | STATUS_NEW | STATUS_OUT => self.not_yet += 1,
            _ => {}
        }
    }

    fn as_array(&self) -> [u32; SHOWN_STATUSES] {
        [self.ported, self.partly, self.not_yet]
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

/// Parses the data file. Returns the rows or the violations of PM-D1 to PM-D3 that stop
/// the parse.
fn parse_rows(text: &str) -> Result<Vec<Row>, Vec<String>> {
    let mut bad = Vec::new();
    // PM-D1.
    if let Some(pos) = text
        .bytes()
        .position(|b| !(b == b'\t' || b == b'\n' || (0x20..=0x7e).contains(&b)))
    {
        bad.push(format!(
            "PM-D1 byte {pos} of the data file is not printable ASCII, tab or LF"
        ));
    }
    if !text.ends_with('\n') || text.ends_with("\n\n") {
        bad.push("PM-D1 the data file must end with exactly one LF".to_string());
    }
    let lines: Vec<&str> = text.split('\n').collect();
    // The last element after the final LF is empty.
    let body = &lines[..lines.len().saturating_sub(1)];
    if body.iter().any(|l| l.is_empty()) {
        bad.push("PM-D1 the data file has an empty line".to_string());
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    // PM-D2.
    let header_line = HEADER.join("\t");
    if body.first().copied() != Some(header_line.as_str()) {
        return Err(vec![format!(
            "PM-D2 the header line must be exactly: {header_line}"
        )]);
    }
    let mut rows = Vec::new();
    for (n, line) in body.iter().enumerate().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != HEADER.len() {
            bad.push(format!(
                "PM-D2 line {} of the data file has {} fields, not {}",
                n + 1,
                f.len(),
                HEADER.len()
            ));
            continue;
        }
        let Ok(number) = f[COL_LINE].parse::<u32>() else {
            bad.push(format!(
                "PM-D3 line {} of the data file: `line` is not a number",
                n + 1
            ));
            continue;
        };
        rows.push(Row {
            c_file: f[COL_C_FILE].to_string(),
            line: number,
            function: f[COL_FUNCTION].to_string(),
            area: f[COL_AREA].to_string(),
            status: f[COL_STATUS].to_string(),
            issue: f[COL_ISSUE].to_string(),
            question: f[COL_QUESTION].to_string(),
            rust: f[COL_RUST].to_string(),
            check: f[COL_CHECK].to_string(),
            note: f[COL_NOTE].to_string(),
            api: f[COL_API].to_string(),
        });
    }
    if bad.is_empty() { Ok(rows) } else { Err(bad) }
}

/// PM-D3: counts, order and double keys.
fn check_table(rows: &[Row]) -> Vec<String> {
    let mut bad = Vec::new();
    if rows.len() != EXPECTED_ROWS {
        bad.push(format!(
            "PM-D3 the data file has {} rows, not {EXPECTED_ROWS}",
            rows.len()
        ));
    }
    let files: BTreeSet<&str> = rows.iter().map(|r| r.c_file.as_str()).collect();
    if files.len() != EXPECTED_C_FILES {
        bad.push(format!(
            "PM-D3 the data file has {} distinct c_file values, not {EXPECTED_C_FILES}",
            files.len()
        ));
    }
    for pair in rows.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let order = a
            .c_file
            .as_bytes()
            .cmp(b.c_file.as_bytes())
            .then(a.line.cmp(&b.line));
        match order {
            std::cmp::Ordering::Less => {}
            std::cmp::Ordering::Equal => bad.push(format!(
                "PM-D3 {}: same c_file and line as the row above",
                b.id()
            )),
            std::cmp::Ordering::Greater => {
                bad.push(format!("PM-D3 {}: the rows are not sorted", b.id()))
            }
        }
    }
    bad
}

/// PM-D11: column `api`, the public rows.
fn check_api(rows: &[Row]) -> Vec<String> {
    let mut bad = Vec::new();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    let mut public = 0;
    for r in rows {
        let marked = !r.api.is_empty();
        if marked && !r.is_public() {
            bad.push(format!(
                "PM-D11 {}: `api` is `{}`, not `{API_YES}` or empty",
                r.id(),
                r.api
            ));
        }
        if r.is_public() {
            public += 1;
            if !r.c_file.starts_with(PUBLIC_SRC_PREFIX) {
                bad.push(format!(
                    "PM-D11 {}: `api` is `{API_YES}` on a file outside `{PUBLIC_SRC_PREFIX}`",
                    r.id()
                ));
            }
            if !names.insert(r.function.as_str()) {
                bad.push(format!(
                    "PM-D11 {}: two public rows have this function name",
                    r.id()
                ));
            }
        }
    }
    if public != PUBLIC_API_ROWS {
        bad.push(format!(
            "PM-D11 {public} rows have `api` `{API_YES}`, not {PUBLIC_API_ROWS}"
        ));
    }
    bad
}

fn is_issue_key(text: &str) -> bool {
    text.strip_prefix("RR-")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn is_question(text: &str) -> bool {
    text.strip_prefix(QUESTION_PREFIX)
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// PM-D4 and PM-D5 for one row; no file is read.
fn check_row_rules(r: &Row) -> Vec<String> {
    let id = r.id();
    let mut bad = Vec::new();
    if !STATUSES.contains(&r.status.as_str()) {
        bad.push(format!("PM-D4 {id}: unknown status `{}`", r.status));
        return bad;
    }
    if !r.issue.is_empty() && !is_issue_key(&r.issue) {
        bad.push(format!(
            "PM-D4 {id}: `issue` is not empty and not RR-<digits>"
        ));
    }
    if !r.question.is_empty() && !is_question(&r.question) {
        bad.push(format!(
            "PM-D4 {id}: `question` is not `{QUESTION_PREFIX}<digits>`"
        ));
    }
    if !r.question.is_empty() && r.status != STATUS_OUT {
        bad.push(format!(
            "PM-D4 {id}: `question` is set on a row that is not `Out`"
        ));
    }
    if r.area.is_empty() || r.area.len() > AREA_LENGTH_LIMIT {
        bad.push(format!(
            "PM-D4 {id}: `area` is empty or longer than {AREA_LENGTH_LIMIT} characters"
        ));
    }
    match r.status.as_str() {
        STATUS_DONE => {
            if r.rust.is_empty() || r.check.is_empty() || !r.issue.is_empty() {
                bad.push(format!(
                    "PM-D5 {id}: `Done` needs `rust` and `check` and no `issue`"
                ));
            }
        }
        STATUS_PARTLY => {
            if r.rust.is_empty() || r.note.is_empty() {
                bad.push(format!("PM-D5 {id}: `Partly` needs `rust` and `note`"));
            }
            if r.check.is_empty() && !r.note.contains(NO_TEST_WORDS) {
                bad.push(format!(
                    "PM-D5 {id}: `Partly` with an empty `check` needs the words `{NO_TEST_WORDS}` in `note`"
                ));
            }
        }
        STATUS_PLANNED | STATUS_NEW => {
            if r.issue.is_empty() || !r.rust.is_empty() || !r.check.is_empty() {
                bad.push(format!(
                    "PM-D5 {id}: `{}` needs `issue` and an empty `rust` and `check`",
                    r.status
                ));
            }
        }
        _ => {
            if r.note.is_empty() || !r.issue.is_empty() || !r.rust.is_empty() || !r.check.is_empty()
            {
                bad.push(format!(
                    "PM-D5 {id}: `Out` needs a `note` and an empty `issue`, `rust` and `check`"
                ));
            }
        }
    }
    bad
}

/// The words of a line: runs of letters, digits and underscore.
fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
}

/// The code of a line: empty for a line that starts with `//`, else the text before
/// the first `//` (RR-237, PM-T7).
fn code_part(line: &str) -> &str {
    let t = line.trim_start();
    if t.starts_with(COMMENT_START) {
        return "";
    }
    line.split_once(COMMENT_START)
        .map_or(line, |(code, _)| code)
}

/// The words of a code line after the visibility and qualifier words (RR-237, PM-T7):
/// `pub`, `pub(crate)`, `pub(super)`, `pub(in <path>)`, `async`, `unsafe`, `extern`, and
/// `const` when `fn` follows it.
fn definition_words(code: &str) -> Vec<&str> {
    let mut rest = code.trim_start();
    if let Some(after) = rest.strip_prefix("pub(") {
        rest = after.split_once(')').map_or("", |(_, tail)| tail);
    }
    let w: Vec<&str> = words(rest).collect();
    let mut at = 0;
    while at < w.len() {
        let skip = match w[at] {
            "pub" | "async" | "unsafe" | "extern" => true,
            "const" => w[at + 1..]
                .iter()
                .find(|x| !matches!(**x, "async" | "unsafe" | "extern"))
                .is_some_and(|x| *x == "fn"),
            _ => false,
        };
        if !skip {
            break;
        }
        at += 1;
    }
    w[at..].to_vec()
}

/// True when the code line defines `name` with the keyword `fn` and has `(` right after
/// the name or after its generics.
fn is_fn_definition(line: &str, name: &str) -> bool {
    let code = code_part(line);
    let w = definition_words(code);
    w.len() >= 2
        && w[0] == "fn"
        && w[1] == name
        && code.find(&format!("fn {name}")).is_some_and(|p| {
            code[p + "fn ".len() + name.len()..]
                .trim_start()
                .starts_with(['(', '<'])
        })
}

/// Number of definitions of the item in the source: the keyword is the first word of
/// the code line after the qualifier words, and the next word is the name (RR-237,
/// PM-T7, PM-D6).
fn count_definitions(source: &str, name: &str) -> usize {
    source
        .lines()
        .filter(|line| {
            let w = definition_words(code_part(line));
            w.len() >= 2 && ITEM_KEYWORDS.contains(&w[0]) && w[1] == name
        })
        .count()
}

/// Splits `<path>::<name>`.
fn split_entry(entry: &str) -> Option<(&str, &str)> {
    let (path, name) = entry.rsplit_once("::")?;
    if path.is_empty() || name.is_empty() {
        None
    } else {
        Some((path, name))
    }
}

/// True when the path has no empty component, no `.` or `..` component and no backslash
/// (RR-237, PM-T7).
fn path_is_clean(path: &str) -> bool {
    !path.contains('\\')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// The crate and the part (`src` or `tests`) of a path under `crates/`, or `None`.
fn library_path_parts(path: &str) -> Option<(&str, &str)> {
    if !path_is_clean(path) {
        return None;
    }
    let rest = path.strip_prefix("crates/")?;
    let (krate, rest) = rest.split_once('/')?;
    if !LIBRARY_CRATES.contains(&krate) || !path.ends_with(".rs") {
        return None;
    }
    let (part, _) = rest.split_once('/')?;
    Some((krate, part))
}

struct Sources {
    base: PathBuf,
    cache: HashMap<String, Option<String>>,
}

impl Sources {
    fn new(base: PathBuf) -> Self {
        Sources {
            base,
            cache: HashMap::new(),
        }
    }

    fn get(&mut self, path: &str) -> Option<&str> {
        let base = &self.base;
        self.cache
            .entry(path.to_string())
            .or_insert_with(|| std::fs::read_to_string(base.join(path)).ok())
            .as_deref()
    }
}

/// PM-D6 for one entry of `rust`.
fn check_rust_entry(src: &mut Sources, id: &str, entry: &str) -> Option<String> {
    let Some((path, name)) = split_entry(entry) else {
        return Some(format!("PM-D6 {id}: `{entry}` is not <path>::<item>"));
    };
    match library_path_parts(path) {
        Some((_, SRC_PART)) => {}
        _ => {
            return Some(format!(
                "PM-D6 {id}: `{path}` is not a clean `.rs` file under `src` of a library crate"
            ));
        }
    }
    match src.get(path) {
        None => Some(format!("PM-D6 {id}: the file `{path}` does not exist")),
        Some(text) => match count_definitions(text, name) {
            1 => None,
            0 => Some(format!(
                "PM-D6 {id}: `{path}` does not define the item `{name}`"
            )),
            n => Some(format!(
                "PM-D6 {id}: `{path}` defines `{name}` {n} times; name the type and say the method in the note"
            )),
        },
    }
}

/// For the first `fn <name>(` in the source that has `#[test]` among the attribute
/// lines right above it (lines that start with `#[`; comment lines between are
/// skipped): `Some(ignored)`, where `ignored` tells whether `#[ignore` is among them.
fn test_attributes(source: &str, name: &str) -> Option<bool> {
    let lines: Vec<&str> = source.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !is_fn_definition(line, name) {
            continue;
        }
        let mut is_test = false;
        let mut ignored = false;
        for above in lines[..i].iter().rev() {
            let t = above.trim();
            if t.starts_with("#[") {
                is_test |= t == TEST_ATTRIBUTE;
                ignored |= t.starts_with(IGNORE_ATTRIBUTE);
            } else if !t.starts_with(COMMENT_START) {
                break;
            }
        }
        if is_test {
            return Some(ignored);
        }
    }
    None
}

/// PM-D7 for one entry of `check`.
fn check_test_entry(src: &mut Sources, id: &str, entry: &str) -> Option<String> {
    let Some((path, name)) = split_entry(entry) else {
        return Some(format!("PM-D7 {id}: `{entry}` is not <path>::<test name>"));
    };
    if library_path_parts(path).is_none_or(|(_, part)| part != SRC_PART && part != TESTS_PART) {
        return Some(format!(
            "PM-D7 {id}: `{path}` is not a clean `.rs` file under `src` or `tests` of a library crate"
        ));
    }
    let Some(text) = src.get(path) else {
        return Some(format!("PM-D7 {id}: the file `{path}` does not exist"));
    };
    match test_attributes(text, name) {
        None => Some(format!("PM-D7 {id}: `{path}` has no `#[test] fn {name}(`")),
        Some(true)
            if !(name.starts_with(LOCAL_TEST_NAME) && path.starts_with(LOCAL_TEST_PREFIX)) =>
        {
            Some(format!(
                "PM-D7 {id}: `{name}` is ignored; only `{LOCAL_TEST_NAME}` tests under `{LOCAL_TEST_PREFIX}` may be"
            ))
        }
        Some(_) => None,
    }
}

/// PM-D12 (RR-238): the left-out rows.
fn check_left_out(rows: &[Row]) -> Vec<String> {
    let mut bad = Vec::new();
    for r in rows {
        let class = left_out_class(&r.note);
        let not_out = r.status != STATUS_OUT;
        if let Some(i) = class
            && not_out
        {
            bad.push(format!(
                "PM-D12 {}: note starts `{}` on a row that is not `{STATUS_OUT}`",
                r.id(),
                LEFT_OUT_CLASSES[i].0
            ));
        }
        let public_out = r.is_public() && !not_out;
        let no_question = r.question.is_empty();
        if public_out && class.is_none() && no_question {
            bad.push(format!(
                "PM-D12 {}: public `{STATUS_OUT}` row needs a left-out note start or a `question`",
                r.id()
            ));
        }
    }
    let left_out = rows.iter().filter(|r| r.is_left_out()).count();
    if left_out != LEFT_OUT_ROWS {
        bad.push(format!(
            "PM-D12 {left_out} public rows are left out, not {LEFT_OUT_ROWS}"
        ));
    }
    bad
}

/// PM-D1 to PM-D7 and PM-D12 on the data file text.
fn check_data(text: &str, src: &mut Sources) -> (Vec<Row>, Vec<String>) {
    let rows = match parse_rows(text) {
        Ok(rows) => rows,
        Err(bad) => return (Vec::new(), bad),
    };
    let mut bad = check_table(&rows);
    bad.extend(check_api(&rows));
    bad.extend(check_left_out(&rows));
    for r in &rows {
        bad.extend(check_row_rules(r));
        let id = r.id();
        bad.extend(
            r.rust
                .split(' ')
                .filter(|e| !e.is_empty())
                .filter_map(|e| check_rust_entry(src, &id, e)),
        );
        bad.extend(
            r.check
                .split(' ')
                .filter(|e| !e.is_empty())
                .filter_map(|e| check_test_entry(src, &id, e)),
        );
    }
    (rows, bad)
}

// ---------------------------------------------------------------------------------
// Counts and table (RR-237, A6, PM-U1 to PM-U3)
// ---------------------------------------------------------------------------------

/// The counts of the rows that `keep` accepts: of all of them and of each area.
fn count_rows(rows: &[Row], keep: impl Fn(&Row) -> bool) -> (Counts, BTreeMap<String, Counts>) {
    let mut all = Counts::default();
    let mut by_area: BTreeMap<String, Counts> = BTreeMap::new();
    for r in rows.iter().filter(|r| keep(r)) {
        all.add(&r.status);
        by_area.entry(r.area.clone()).or_default().add(&r.status);
    }
    (all, by_area)
}

/// PM-U3: the split of the squares of a bar. Step 1: whole part of `BAR_CELLS * c / t`.
/// Step 2: the squares that are left go one each to the statuses with the largest
/// remainder, an earlier status first on a tie. Step 3: a status with a count and no square
/// takes one from the status with the most squares, a later status first on a tie.
fn split_cells(c: [u32; SHOWN_STATUSES]) -> [usize; SHOWN_STATUSES] {
    let t: usize = c.iter().map(|&x| x as usize).sum();
    let mut n = [0usize; SHOWN_STATUSES];
    if t == 0 {
        return n;
    }
    let mut rest = [0usize; SHOWN_STATUSES];
    for k in 0..SHOWN_STATUSES {
        n[k] = BAR_CELLS * c[k] as usize / t;
        rest[k] = BAR_CELLS * c[k] as usize % t;
    }
    let mut order = [0usize, 1, 2];
    order.sort_by_key(|&k| (std::cmp::Reverse(rest[k]), k));
    let left = BAR_CELLS - n.iter().sum::<usize>();
    for &k in order.iter().take(left) {
        n[k] += 1;
    }
    for k in 0..SHOWN_STATUSES {
        if c[k] > 0 && n[k] == 0 {
            let big = (0..SHOWN_STATUSES).max_by_key(|&j| (n[j], j)).unwrap_or(0);
            n[big] -= 1;
            n[k] += 1;
        }
    }
    n
}

/// The bar of a row: ported squares, then partly, then not yet (PM-U3).
fn bar(c: &Counts) -> String {
    let n = split_cells(c.as_array());
    let mut s = String::new();
    for (k, square) in [SQUARE_PORTED, SQUARE_PARTLY, SQUARE_NOT_YET]
        .into_iter()
        .enumerate()
    {
        s.extend(std::iter::repeat_n(square, n[k]));
    }
    s
}

/// One line of the table (PM-U2).
fn table_row(name: &str, c: &Counts) -> String {
    format!(
        "| {name} | {} | {} | {} | {} | {} |",
        bar(c),
        c.ported,
        c.partly,
        c.not_yet,
        c.total()
    )
}

/// The table: head, align line, the row of all, then a row of each area that has a counted
/// row, in byte order of the names (PM-U2).
fn table_lines(public: &Counts, areas: &BTreeMap<String, Counts>) -> Vec<String> {
    let mut lines = vec![
        TABLE_HEADER.to_string(),
        TABLE_ALIGN.to_string(),
        table_row(TABLE_ALL_NAME, public),
    ];
    lines.extend(
        areas
            .iter()
            .filter(|(_, c)| c.total() > 0)
            .map(|(name, c)| table_row(name, c)),
    );
    lines
}

// ---------------------------------------------------------------------------------
// README block
// ---------------------------------------------------------------------------------

/// Wraps `text` greedily at `width` columns. The first line starts with `first`, the
/// others with `next`.
fn wrap(text: &str, width: usize, first: &str, next: &str) -> String {
    let mut out = String::new();
    let mut line = String::from(first);
    let mut fresh = true;
    for word in text.split_whitespace() {
        if !fresh && line.len() + 1 + word.len() > width {
            out.push_str(&line);
            out.push('\n');
            line = String::from(next);
            fresh = true;
        }
        if !fresh {
            line.push(' ');
        }
        line.push_str(word);
        fresh = false;
    }
    out.push_str(&line);
    out.push('\n');
    out
}

/// The text between the two marker lines of the README (RR-237, A6.4, PM-R2).
fn readme_block(rows: &[Row]) -> String {
    let (counted, areas) = count_rows(rows, Row::is_counted);
    let (whole, all_areas) = count_rows(rows, |_| true);
    let public_files: BTreeSet<&str> = rows
        .iter()
        .filter(|r| r.is_public())
        .map(|r| r.c_file.as_str())
        .collect();
    let all_files: BTreeSet<&str> = rows.iter().map(|r| r.c_file.as_str()).collect();
    let public_rows = rows.iter().filter(|r| r.is_public()).count();
    let left_out: Vec<&Row> = rows.iter().filter(|r| r.is_left_out()).collect();
    let shown_areas = areas.values().filter(|c| c.total() > 0).count();
    let questions = rows
        .iter()
        .filter(|r| r.is_counted() && r.status == STATUS_OUT && !r.question.is_empty())
        .count();
    let left_out_questions = left_out.iter().filter(|r| !r.question.is_empty()).count();
    let status_counts: Vec<usize> = STATUSES
        .iter()
        .map(|s| rows.iter().filter(|r| r.status == *s).count())
        .collect();
    let whole_statuses: Vec<String> = STATUSES
        .iter()
        .zip(&status_counts)
        .map(|(s, n)| format!("`{s}` {n}"))
        .collect();
    let class_texts: Vec<String> = LEFT_OUT_CLASSES
        .iter()
        .enumerate()
        .map(|(i, (start, why))| {
            let n = left_out
                .iter()
                .filter(|r| left_out_class(&r.note) == Some(i))
                .count();
            format!("`{start}` ({n}; {why})")
        })
        .collect();
    let mut s = String::new();
    let open = README_OPEN_TEMPLATE
        .replace("{counted}", &counted.total().to_string())
        .replace("{public}", &public_rows.to_string())
        .replace("{left_out}", &left_out.len().to_string())
        .replace("{all}", &whole.total().to_string())
        .replace("{data_file}", DATA_FILE);
    s.push_str(&wrap(&open, README_WRAP, "", ""));
    s.push('\n');
    let legend = README_LEGEND_TEMPLATE
        .replace("{ported}", &SQUARE_PORTED.to_string())
        .replace("{partly}", &SQUARE_PARTLY.to_string())
        .replace("{not_yet}", &SQUARE_NOT_YET.to_string())
        .replace("{cells}", &BAR_CELLS.to_string());
    let _ = writeln!(s, "{legend}");
    s.push('\n');
    for line in table_lines(&counted, &areas) {
        let _ = writeln!(s, "{line}");
    }
    s.push('\n');
    let _ = writeln!(s, "{README_DETAILS_OPEN}");
    let _ = writeln!(s, "{README_SUMMARY}");
    s.push('\n');
    s.push_str(&wrap(
        &format!(
            "Public C API: each function that a line of `src/rtklib.h` starting with `EXPORT` declares, at its one definition in `src/` that is not `static` and not in a `LAPACK` block; column `api` is `yes` on its row. Callbacks that a program writes (`showmsg`, `settspan`, `settime`) are not in it. {} functions in {} files. Table counts {} of them, all but the left-out ones (last item below), and shows the {} of {} areas that have a counted function. Squares split by largest remainder; status above 0 gets one square at least. A test makes table and this text from the data file.",
            public_rows,
            public_files.len(),
            counted.total(),
            shown_areas,
            all_areas.len()
        ),
        README_WRAP,
        "",
        "",
    ));
    s.push('\n');
    s.push_str(&wrap(
        &format!(
            "Whole data file: {} C function definitions in {} files, {} areas: {}.",
            whole.total(),
            all_files.len(),
            all_areas.len(),
            whole_statuses.join(", ")
        ),
        README_WRAP,
        "",
        "",
    ));
    s.push('\n');
    let items = [
        format!(
            "Ported ({}, `Done` in data file): Rust code in a library crate does the work of the C function. Named test (column `check`) checks result against output of C program built from reference commit, C unit test (`test/utest`), or cited standard. Some tests need receiver logs not in repo; their names start with `local_`. Port differs from C on purpose in a case its checks do not have, or inside stated tolerance of a check; rustdoc in the file of the Rust item (column `rust`) names the known difference.",
            counted.ported
        ),
        format!(
            "Partly ported ({}, `Partly`): Rust code does part of the work, or all of it without named check. Column `note`: what is missing.",
            counted.partly
        ),
        format!(
            "Not ported yet ({}, `Planned`, `New` or `Out`): data file does not count the work as ported. Rust code for a part can exist without check; column `note` says so where known. Its `Out` rows ({}) have no task and wait for an open project question (column `question`).",
            counted.not_yet, questions
        ),
        format!(
            "Left out ({}, `{STATUS_OUT}`): port needs no Rust function of its own. Column `note` starts with the reason: {}. For {} of them column `question` names an open project question.",
            left_out.len(),
            class_texts.join(", "),
            left_out_questions
        ),
    ];
    for item in items {
        s.push_str(&wrap(&item, README_WRAP, "- ", "  "));
    }
    s.push('\n');
    s.push_str(&wrap(README_ISSUE_TEXT, README_WRAP, "", ""));
    s.push('\n');
    s.push_str(&wrap(README_CRATE_DOC_TEXT, README_WRAP, "", ""));
    s.push('\n');
    let _ = writeln!(s, "{README_DETAILS_CLOSE}");
    s
}

/// PM-R5: the open text of the block (paragraph and legend, not the table) has at most
/// `README_OPEN_LINES_MAX` lines, each at most `README_WRAP` bytes.
fn check_open_text(block: &str) -> Vec<String> {
    let open: Vec<&str> = block
        .lines()
        .take_while(|l| *l != README_DETAILS_OPEN)
        .filter(|l| {
            let table_or_empty = l.is_empty() || l.starts_with('|');
            !table_or_empty
        })
        .collect();
    let mut bad = Vec::new();
    if open.len() > README_OPEN_LINES_MAX {
        bad.push(format!(
            "PM-R5 the open text has {} lines, at most {README_OPEN_LINES_MAX}",
            open.len()
        ));
    }
    bad.extend(
        open.iter()
            .filter(|l| l.len() > README_WRAP)
            .map(|l| format!("PM-R5 an open line has more than {README_WRAP} bytes: {l}")),
    );
    bad
}

/// PM-U4: outside the block `README.md` is ASCII; inside it only the three squares are not.
fn check_characters(readme: &str) -> Vec<String> {
    let (Some(b), Some(e)) = (readme.find(README_BEGIN), readme.find(README_END)) else {
        return vec!["PM-U4 the markers are missing".to_string()];
    };
    let squares = [SQUARE_PORTED, SQUARE_PARTLY, SQUARE_NOT_YET];
    let mut bad = Vec::new();
    for (pos, c) in readme.char_indices() {
        let inside = b < pos && pos < e;
        let allowed = c.is_ascii() || (inside && squares.contains(&c));
        if !allowed {
            bad.push(format!(
                "PM-U4 character U+{:04X} at byte {pos} of the README is not allowed there",
                u32::from(c)
            ));
        }
    }
    bad
}

/// PM-R1: the Status heading is line 7, line 8 is empty, line 9 is the begin marker and line 10
/// starts the open paragraph; after the end marker stands exactly one empty line, then the
/// heading of the next section.
fn check_block_lines(readme: &str) -> Result<(), String> {
    let lines: Vec<&str> = readme.lines().collect();
    let at = |n: usize| lines.get(n - 1).copied();
    if at(README_STATUS_LINE) != Some(README_STATUS_HEADING) {
        return Err(format!(
            "line {README_STATUS_LINE} must be `{README_STATUS_HEADING}`"
        ));
    }
    if at(README_STATUS_LINE + 1) != Some("") {
        return Err(format!("line {} must be empty", README_STATUS_LINE + 1));
    }
    if at(README_STATUS_LINE + 2) != Some(README_BEGIN) {
        return Err(format!(
            "line {} must be `{README_BEGIN}`",
            README_STATUS_LINE + 2
        ));
    }
    if !at(README_STATUS_LINE + 3).is_some_and(|l| l.starts_with(README_OPEN_START)) {
        return Err(format!(
            "line {} must start with `{README_OPEN_START}`",
            README_STATUS_LINE + 3
        ));
    }
    let end = lines
        .iter()
        .position(|l| *l == README_END)
        .ok_or_else(|| format!("no line `{README_END}`"))?;
    if lines.get(end + 1) != Some(&"") || lines.get(end + 2) != Some(&README_NEXT_HEADING) {
        return Err(format!(
            "after `{README_END}` must stand one empty line, then `{README_NEXT_HEADING}`"
        ));
    }
    Ok(())
}

/// The README with the block replaced; an error text when the markers are wrong (PM-R1).
fn replace_block(readme: &str, block: &str) -> Result<String, String> {
    let begin_line = format!("{README_BEGIN}\n");
    let end_line = format!("{README_END}\n");
    if readme.matches(README_BEGIN).count() != 1 || readme.matches(README_END).count() != 1 {
        return Err(format!(
            "`{README_BEGIN}` and `{README_END}` must each stand once"
        ));
    }
    let (Some(b), Some(e)) = (readme.find(&begin_line), readme.find(&end_line)) else {
        return Err("a marker is not on a line of its own".to_string());
    };
    if e < b {
        return Err("the end marker stands before the begin marker".to_string());
    }
    let status = readme
        .find(&format!("\n{README_STATUS_HEADING}\n"))
        .ok_or_else(|| format!("no section `{README_STATUS_HEADING}`"))?;
    let section_end = readme[status + 1..]
        .find("\n## ")
        .map_or(readme.len(), |p| p + status + 1);
    if !(status < b && e < section_end) {
        return Err(format!(
            "the markers are not inside section `{README_STATUS_HEADING}`"
        ));
    }
    let mut out = String::new();
    out.push_str(&readme[..b + begin_line.len()]);
    out.push_str(block);
    out.push_str(&readme[e..]);
    Ok(out)
}

// ---------------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------------

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path))
        .unwrap_or_else(|e| panic!("PM-T2 cannot read {path}: {e}"))
}

#[test]
fn port_map_matches_its_files() {
    let update = std::env::var_os(UPDATE_VARIABLE).is_some_and(|v| v == "1");
    let data = read(DATA_FILE);
    let mut src = Sources::new(root());
    let (rows, bad) = check_data(&data, &mut src);
    assert!(
        bad.is_empty(),
        "{}\nPM-D1 to PM-D7, PM-D11 and PM-D12: {DATA_FILE} breaks {} rule(s)",
        bad.join("\n"),
        bad.len()
    );
    let block = readme_block(&rows);
    let readme = read(README_FILE);
    let new_readme = replace_block(&readme, &block).unwrap_or_else(|e| panic!("PM-R1 {e}"));
    let mut bad = check_open_text(&block);
    bad.extend(check_characters(&new_readme));
    assert!(
        bad.is_empty(),
        "{}\nPM-R5 and PM-U4: the block breaks {} rule(s)",
        bad.join("\n"),
        bad.len()
    );
    if update {
        check_block_lines(&new_readme).unwrap_or_else(|e| panic!("PM-R1 {e}"));
        std::fs::write(root().join(README_FILE), &new_readme)
            .expect("PM-T2 cannot write the README");
        return;
    }
    check_block_lines(&readme).unwrap_or_else(|e| panic!("PM-R1 {e}"));
    assert!(
        readme == new_readme,
        "PM-R1 the block of {README_FILE} differs from the text made from {DATA_FILE}; run: {UPDATE_COMMAND}"
    );
}

// ---------------------------------------------------------------------------------
// Unit tests of the helpers (RR-237, PM-T10)
// ---------------------------------------------------------------------------------

#[cfg(test)]
mod helpers {
    use super::*;

    fn row(status: &str) -> Row {
        Row {
            c_file: "src/x.c".into(),
            line: 1,
            function: "f".into(),
            area: "Area".into(),
            status: status.into(),
            ..Row::default()
        }
    }

    fn rules(r: &Row) -> Vec<String> {
        check_row_rules(r)
    }

    #[test]
    fn wrap_keeps_width_and_indent() {
        let t = wrap("aaa bbb ccc ddd", 8, "- ", "  ");
        assert_eq!(t, "- aaa\n  bbb\n  ccc\n  ddd\n");
    }

    #[test]
    fn row_rule_done() {
        let mut r = row(STATUS_DONE);
        assert!(!rules(&r).is_empty());
        r.rust = "a".into();
        r.check = "b".into();
        assert!(rules(&r).is_empty());
        r.issue = "RR-1".into();
        assert!(!rules(&r).is_empty());
    }

    #[test]
    fn row_rule_partly() {
        let mut r = row(STATUS_PARTLY);
        r.rust = "a".into();
        r.note = "x".into();
        assert!(!rules(&r).is_empty(), "no check and no words");
        r.note = format!("x; {NO_TEST_WORDS}");
        assert!(rules(&r).is_empty());
        r.note.clear();
        r.check = "b".into();
        assert!(!rules(&r).is_empty(), "empty note");
        r.note = "x".into();
        r.rust.clear();
        assert!(!rules(&r).is_empty(), "empty rust");
    }

    #[test]
    fn row_rule_planned_new_out() {
        for s in [STATUS_PLANNED, STATUS_NEW] {
            let mut r = row(s);
            assert!(!rules(&r).is_empty(), "no issue");
            r.issue = "RR-9".into();
            assert!(rules(&r).is_empty());
            r.rust = "a".into();
            assert!(!rules(&r).is_empty());
        }
        let mut r = row(STATUS_OUT);
        assert!(!rules(&r).is_empty(), "no note");
        r.note = "n".into();
        assert!(rules(&r).is_empty());
        r.issue = "RR-9".into();
        assert!(!rules(&r).is_empty());
        r.issue.clear();
        r.question = "RR-153 Q2".into();
        assert!(rules(&r).is_empty());
        let mut p = row(STATUS_PLANNED);
        p.issue = "RR-9".into();
        p.question = "RR-153 Q2".into();
        assert!(!rules(&p).is_empty(), "question only on Out");
    }

    #[test]
    fn row_rule_field_forms() {
        let mut r = row(STATUS_OUT);
        r.note = "n".into();
        r.question = "RR-153 Qx".into();
        assert!(!rules(&r).is_empty());
        r.question.clear();
        r.area = "x".repeat(AREA_LENGTH_LIMIT + 1);
        assert!(!rules(&r).is_empty());
        r.area = "ok".into();
        r.status = "Maybe".into();
        assert!(!rules(&r).is_empty());
    }

    #[test]
    fn item_and_test_definitions() {
        let text = "pub const fn alpha(x: u8) {}\n\n#[test]\n/// doc\nfn beta_test() {}\n\n#[test]\n#[ignore = \"x\"]\nfn local_gamma() {}\nstruct Delta;\n";
        assert_eq!(count_definitions(text, "alpha"), 1);
        assert_eq!(count_definitions(text, "Delta"), 1);
        assert_eq!(count_definitions(text, "alph"), 0);
        assert_eq!(count_definitions(text, "gamma"), 0);
        assert_eq!(test_attributes(text, "beta_test"), Some(false));
        assert_eq!(test_attributes(text, "local_gamma"), Some(true));
        assert_eq!(test_attributes(text, "alpha"), None);
    }

    #[test]
    fn definition_search_reads_only_code() {
        // False: a doc comment, a comment, a string and a trailing comment (PM-T7).
        for line in [
            "//! The C type obsd_t",
            "// fn x(",
            "let s = \"fn x(\";",
            "let a = 1; // fn x(",
        ] {
            assert_eq!(count_definitions(line, "x"), 0, "{line}");
            assert!(!is_fn_definition(line, "x"), "{line}");
        }
        assert_eq!(count_definitions("//! The C type obsd_t", "obsd_t"), 0);
        // True: qualifiers and indentation.
        for line in [
            "pub(crate) fn x(a: u8) {}",
            "    fn x() {}",
            "pub(in crate::a) const unsafe fn x() {}",
            "pub async fn x<T>() {}",
        ] {
            assert_eq!(count_definitions(line, "x"), 1, "{line}");
            assert!(is_fn_definition(line, "x"), "{line}");
        }
        // An item `const x` is a definition of the const; `const` before `fn` is a qualifier.
        assert_eq!(count_definitions("pub const x: u8 = 1;", "x"), 1);
        // Two definitions of one name count 2.
        assert_eq!(count_definitions("fn sub() {}\nfn sub() {}\n", "sub"), 2);
    }

    #[test]
    fn test_search_ignores_comments() {
        let only_comment = "#[test]\n// fn x() {}\nfn y() {}\n";
        assert_eq!(test_attributes(only_comment, "x"), None);
        assert_eq!(
            test_attributes("#[test]\n// c\nfn x() {}\n", "x"),
            Some(false)
        );
    }

    #[test]
    fn paths_must_be_clean() {
        for bad in [
            "crates/rtklib2-core/src/../src/time.rs",
            "crates/rtklib2-core/./src/time.rs",
            "crates/rtklib2-core//src/time.rs",
            "crates\\rtklib2-core\\src\\time.rs",
        ] {
            assert!(!path_is_clean(bad), "{bad}");
            assert!(library_path_parts(bad).is_none(), "{bad}");
        }
        assert_eq!(
            library_path_parts("crates/rtklib2-core/src/time.rs"),
            Some(("rtklib2-core", "src"))
        );
    }

    #[test]
    fn entry_checks_on_the_workspace() {
        let mut src = Sources::new(root());
        let ok = "crates/rtklib2-core/src/time.rs::adjust_week";
        assert_eq!(check_rust_entry(&mut src, "id", ok), None);
        let missing = "crates/rtklib2-core/src/time.rs::no_such_item";
        assert!(
            check_rust_entry(&mut src, "id", missing)
                .unwrap()
                .starts_with("PM-D6")
        );
        let gui = "crates/rtklib2-gui/src/main.rs::main";
        assert!(
            check_rust_entry(&mut src, "id", gui)
                .unwrap()
                .starts_with("PM-D6")
        );
        let this = "crates/rtklib2/tests/port_map.rs::paths_must_be_clean";
        assert_eq!(check_test_entry(&mut src, "id", this), None);
        let bad = "crates/rtklib2/tests/port_map.rs::wrap";
        assert!(
            check_test_entry(&mut src, "id", bad)
                .unwrap()
                .starts_with("PM-D7")
        );
    }

    #[test]
    fn data_rules_on_made_up_text() {
        let head = HEADER.join("\t");
        assert!(parse_rows(&format!("{head}\n\n")).is_err(), "empty line");
        assert!(parse_rows(&format!("{head}\r\n")).is_err(), "CR");
        assert!(parse_rows(&head).is_err(), "no final LF");
        assert!(
            parse_rows(&format!("{head}\na\tb\n")).is_err(),
            "field count"
        );
        let one = format!("{head}\nsrc/a.c\t1\tf\tA\tOut\t\t\t\t\tn\t\n");
        assert_eq!(parse_rows(&one).unwrap().len(), 1);
        let rows = parse_rows(&format!(
            "{head}\nsrc/b.c\t1\tf\tA\tOut\t\t\t\t\tn\t\nsrc/a.c\t1\tf\tA\tOut\t\t\t\t\tn\t\n"
        ))
        .unwrap();
        assert!(check_table(&rows).iter().any(|m| m.contains("not sorted")));
    }

    /// A README text of PM-R1 form: six lines, the Status heading, an empty line, the block,
    /// one empty line and the next heading.
    fn readme_of_form() -> String {
        format!(
            "1\n2\n3\n4\n5\n6\n{README_STATUS_HEADING}\n\n{README_BEGIN}\n{README_OPEN_START}old\n{README_END}\n\n{README_NEXT_HEADING}\n"
        )
    }

    #[test]
    fn block_replace_needs_markers_in_status() {
        let ok = readme_of_form();
        let new = replace_block(&ok, "new\n").unwrap();
        assert!(new.contains(&format!("{README_BEGIN}\nnew\n{README_END}\n")));
        assert!(replace_block("# T\n", "x").is_err());
        let outside = format!("# T\n\n## Status\n\n## Next\n{README_BEGIN}\n{README_END}\n");
        assert!(replace_block(&outside, "x").is_err());
    }

    #[test]
    fn block_lines_of_pm_r1_are_checked() {
        let ok = readme_of_form();
        assert!(check_block_lines(&ok).is_ok());
        // Line 8 is not empty.
        let a = ok.replacen("\n\n<!--", "\nx\n<!--", 1);
        assert!(check_block_lines(&a).is_err());
        // One more line before the begin marker.
        let b = ok.replacen("\n\n<!--", "\n\n\n<!--", 1);
        assert!(check_block_lines(&b).is_err());
        // No empty line after the end marker.
        let c = ok.replacen(&format!("{README_END}\n\n"), &format!("{README_END}\n"), 1);
        assert!(check_block_lines(&c).is_err());
        // Two empty lines after the end marker.
        let d = ok.replacen(
            &format!("{README_END}\n\n"),
            &format!("{README_END}\n\n\n"),
            1,
        );
        assert!(check_block_lines(&d).is_err());
        // Line 10 does not start the open paragraph.
        let e = ok.replacen(README_OPEN_START, "Other text ", 1);
        assert!(check_block_lines(&e).is_err());
    }

    #[test]
    fn bar_split_follows_pm_u3() {
        // The seven value sets of rule PM-U3 (RR-237, A6.3; planner model of the rule).
        let cases: [([u32; 3], [usize; 3]); 7] = [
            ([50, 35, 249], [2, 1, 7]),
            ([1, 0, 53], [1, 0, 9]),
            ([1, 1, 1], [4, 3, 3]),
            ([1, 10, 10], [1, 5, 4]),
            ([0, 0, 1], [0, 0, 10]),
            ([1, 1, 30], [1, 1, 8]),
            ([22, 3, 6], [7, 1, 2]),
        ];
        for (c, want) in cases {
            assert_eq!(split_cells(c), want, "{c:?}");
            assert_eq!(split_cells(c).iter().sum::<usize>(), BAR_CELLS, "{c:?}");
        }
        assert_eq!(split_cells([0, 0, 0]), [0, 0, 0]);
    }

    #[test]
    fn table_row_text_for_made_up_counts() {
        let c = Counts {
            ported: 50,
            partly: 35,
            not_yet: 249,
        };
        let line = table_row("**All**", &c);
        let want = format!(
            "| **All** | {}{}{}{}{}{}{}{}{}{} | 50 | 35 | 249 | 334 |",
            SQUARE_PORTED,
            SQUARE_PORTED,
            SQUARE_PARTLY,
            SQUARE_NOT_YET,
            SQUARE_NOT_YET,
            SQUARE_NOT_YET,
            SQUARE_NOT_YET,
            SQUARE_NOT_YET,
            SQUARE_NOT_YET,
            SQUARE_NOT_YET
        );
        assert_eq!(line, want);
    }

    #[test]
    fn area_without_public_rows_has_no_row() {
        let mut areas = BTreeMap::new();
        areas.insert("Beta".to_string(), Counts::default());
        areas.insert(
            "Alpha".to_string(),
            Counts {
                ported: 1,
                partly: 0,
                not_yet: 1,
            },
        );
        let whole = Counts {
            ported: 1,
            partly: 0,
            not_yet: 1,
        };
        let lines = table_lines(&whole, &areas);
        assert_eq!(lines.len(), 4, "head, align, all, one area");
        assert!(lines[3].starts_with("| Alpha |"));
        assert!(!lines.iter().any(|l| l.contains("Beta")));
    }

    fn api_row(c_file: &str, function: &str, api: &str) -> Row {
        Row {
            c_file: c_file.into(),
            line: 1,
            function: function.into(),
            area: "Area".into(),
            status: STATUS_OUT.into(),
            note: "n".into(),
            api: api.into(),
            ..Row::default()
        }
    }

    fn public_rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| api_row("src/x.c", &format!("f{i}"), API_YES))
            .collect()
    }

    #[test]
    fn api_rules_on_four_planted_texts() {
        assert!(check_api(&public_rows(PUBLIC_API_ROWS)).is_empty());
        // `api` is not `yes` or empty.
        let mut a = public_rows(PUBLIC_API_ROWS);
        a[0].api = "no".into();
        assert!(check_api(&a).iter().any(|m| m.starts_with("PM-D11")));
        // `yes` on a row of a file outside `src/`.
        let mut b = public_rows(PUBLIC_API_ROWS);
        b[0].c_file = "app/x.c".into();
        assert!(check_api(&b).iter().any(|m| m.starts_with("PM-D11")));
        // Two public rows with one function name.
        let mut c = public_rows(PUBLIC_API_ROWS);
        c[1].function = c[0].function.clone();
        assert!(check_api(&c).iter().any(|m| m.starts_with("PM-D11")));
        // One public row too few.
        let d = public_rows(PUBLIC_API_ROWS - 1);
        assert!(check_api(&d).iter().any(|m| m.starts_with("PM-D11")));
    }

    #[test]
    fn open_text_and_characters_are_checked() {
        let ok = "one\n\ntwo\n\n| a |\n\n<details>\n";
        assert!(check_open_text(ok).is_empty());
        let long = format!("{}\n\n<details>\n", "x".repeat(README_WRAP + 1));
        assert!(!check_open_text(&long).is_empty());
        let many = "1\n2\n3\n4\n5\n<details>\n";
        assert!(!check_open_text(many).is_empty());
        let readme = format!("a\n{README_BEGIN}\n{SQUARE_PORTED}\n{README_END}\nb\n");
        assert!(check_characters(&readme).is_empty());
        let outside = format!("{SQUARE_PORTED}\n{README_BEGIN}\n{README_END}\n");
        assert!(!check_characters(&outside).is_empty());
        let accent = '\u{00E9}';
        let other = format!("{README_BEGIN}\n{accent}\n{README_END}\n");
        assert!(!check_characters(&other).is_empty());
    }

    fn out_row(function: &str, public: bool, note: &str, question: &str) -> Row {
        Row {
            c_file: "src/x.c".into(),
            line: 1,
            function: function.into(),
            area: "Area".into(),
            status: STATUS_OUT.into(),
            note: note.into(),
            question: question.into(),
            api: if public {
                API_YES.into()
            } else {
                String::new()
            },
            ..Row::default()
        }
    }

    /// Base rows that satisfy PM-D12: `LEFT_OUT_ROWS` left-out rows, one waiting row, one
    /// non-public `Out` row.
    fn left_out_base() -> Vec<Row> {
        let mut rows: Vec<Row> = (0..LEFT_OUT_ROWS)
            .map(|i| out_row(&format!("f{i}"), true, "stub in C: n", ""))
            .collect();
        rows.push(out_row("wait", true, "n", "RR-153 Q2"));
        rows.push(out_row("hidden", false, "n", ""));
        rows
    }

    fn only_d12(bad: &[String]) -> bool {
        !bad.is_empty() && bad.iter().all(|m| m.starts_with("PM-D12 "))
    }

    #[test]
    fn left_out_rules_on_planted_rows() {
        assert!(check_left_out(&left_out_base()).is_empty());
        // (a) a class start on a row that is not `Out`.
        let mut a = left_out_base();
        let mut new_row = out_row("late", false, "dead code in C: n", "");
        new_row.status = STATUS_NEW.into();
        new_row.issue = "RR-9".into();
        a.push(new_row);
        assert!(only_d12(&check_left_out(&a)));
        // (b) a public `Out` row with no class and no question.
        let mut b = left_out_base();
        b[LEFT_OUT_ROWS].question.clear();
        assert!(only_d12(&check_left_out(&b)));
        // (c) one left-out row fewer.
        let mut c = left_out_base();
        c.remove(0);
        assert!(only_d12(&check_left_out(&c)));
        // One note start in other case is no class.
        let mut d = left_out_base();
        d[0].note = "Stub in C: n".into();
        assert!(only_d12(&check_left_out(&d)));
    }

    #[test]
    fn counted_and_left_out_rows() {
        let mut done = out_row("a", true, "x", "");
        done.status = STATUS_DONE.into();
        assert!(done.is_counted() && !done.is_left_out());
        let class_with_question = out_row("b", true, "replaced by Rust means: x", "RR-153 Q2");
        assert!(class_with_question.is_left_out() && !class_with_question.is_counted());
        let waiting = out_row("c", true, "x", "RR-153 Q2");
        assert!(waiting.is_counted() && !waiting.is_left_out());
        let hidden = out_row("d", false, "stub in C: x", "");
        assert!(!hidden.is_counted() && !hidden.is_left_out());
        let mut new = out_row("e", true, "x", "");
        new.status = STATUS_NEW.into();
        assert!(new.is_counted());
    }

    #[test]
    fn block_of_made_up_rows() {
        let mut alpha = out_row("a", true, "x", "");
        alpha.status = STATUS_DONE.into();
        alpha.area = "Alpha".into();
        let mut beta = out_row("b", true, "stub in C: x", "");
        beta.area = "Beta".into();
        let mut gamma = out_row("c", false, "x", "");
        gamma.area = "Gamma".into();
        let block = readme_block(&[alpha, beta, gamma]);
        let all = table_row(
            TABLE_ALL_NAME,
            &Counts {
                ported: 1,
                partly: 0,
                not_yet: 0,
            },
        );
        assert!(block.lines().any(|l| l == all));
        assert!(block.lines().any(|l| l.starts_with("| Alpha |")));
        assert!(!block.lines().any(|l| l.starts_with("| Beta |")));
        assert!(!block.lines().any(|l| l.starts_with("| Gamma |")));
        let joined = block.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(joined.contains("1 of 2 functions"));
        assert!(joined.contains("Left out 1:"));
        assert!(joined.contains("shows the 1 of 3 areas"));
    }
}
