//! The port map: the data file `testdata/port-map/port-map.tsv` lists every C function
//! of the reference (RTKLIB-EX v2.5.1, commit 62d4677) with its status in this port.
//! This test checks the data file (rules PM-D1 to PM-D7 of task RR-237), makes the
//! picture `testdata/port-map/port-map.svg` and the block of `README.md` from it, and
//! fails when the stored files differ.
//!
//! Make the files again with
//! `RTKLIB2_UPDATE_PORT_MAP=1 cargo test -p rtklib2 --test port_map`.
//!
//! Sources of the constants: "RR-153, section 2" is the study of the C functions of
//! epic RR-153; "WCAG 2.1" is the Web Content Accessibility Guidelines 2.1 (relative
//! luminance and contrast ratio, success criteria 1.4.3 and 1.4.11); "RR-237" is the
//! task record of this test. The picture is made by integer arithmetic only, so it has
//! the same bytes on every platform; the contrast check uses `f64` and writes nothing.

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
const HEADER: [&str; 10] = [
    "c_file", "line", "function", "area", "status", "issue", "question", "rust", "check", "note",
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
/// The longest area name (RR-237, 9.2, area length limit).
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
const SVG_FILE: &str = "testdata/port-map/port-map.svg";
const README_FILE: &str = "README.md";
const README_BEGIN: &str = "<!-- port-map:begin -->";
const README_END: &str = "<!-- port-map:end -->";
const README_STATUS_HEADING: &str = "## Status";
/// Line (counted from 1) of the Status heading; lines 1 to 6 are the start of the README (PM-R1).
const README_STATUS_LINE: usize = 7;
/// The heading that follows the block (PM-R1).
const README_NEXT_HEADING: &str = "## Checks against the C program";
/// Summary line of the folded status text (RR-237, A3.3).
const README_SUMMARY: &str = "<summary>Status meaning</summary>";
/// Folded block tags (RR-237, A3.2, PM-R2).
const README_DETAILS_OPEN: &str = "<details>";
const README_DETAILS_CLOSE: &str = "</details>";
/// Last paragraphs of the folded text (RR-237, A3.3).
const README_ISSUE_TEXT: &str = "Column `issue`: owner of the row's work in project tracker (not public): a task, or the epic of the port when no task owns it yet. A check covers data and options of its test, not every input of the function.";
const README_CRATE_DOC_TEXT: &str =
    "Crate doc of `rtklib2` (`crates/rtklib2/src/lib.rs`) says what the library does today.";
/// Wrap width of the README block (RR-237, 9.2).
const README_WRAP: usize = 88;

// Picture layout (RR-237, 9.2, final values of the implementer). All in pixels.
/// Corner radius of the panel (RR-237, 9.2; decoration).
const PANEL_RADIUS: u32 = 6;
/// Divisor of the font size for the depth of a text box below its baseline (RR-237,
/// 9.2: baseline plus a quarter of the font size).
const TEXT_DEPTH_DIVISOR: u32 = 4;
/// Number of statuses of the picture: ported, partly, not yet, no task (RR-237, D5).
const SEGMENTS: usize = 4;
/// Number of number columns of the table: the four statuses and the total (RR-237, PM-S5).
const NUMBER_COLUMNS: usize = 5;
/// Percent base of the width factor (RR-237, 9.2).
const PERCENT: u32 = 100;
/// Length of a year, of a month, and of the date pattern `YYYY-MM` that PM-S4 refuses.
const YEAR_DIGITS: usize = 4;
const MONTH_DIGITS: usize = 2;
const DATE_PATTERN_LEN: usize = YEAR_DIGITS + 1 + MONTH_DIGITS;
// WCAG 2.1: thresholds of success criteria 1.4.3 (text) and 1.4.11 (graphics), and the
// formulas of relative luminance and contrast ratio.
const TEXT_CONTRAST_MIN: f64 = 4.5;
const GRAPHIC_CONTRAST_MIN: f64 = 3.0;
const SRGB_LINEAR_LIMIT: f64 = 0.03928;
const SRGB_LINEAR_DIVISOR: f64 = 12.92;
const SRGB_OFFSET: f64 = 0.055;
const SRGB_SCALE: f64 = 1.055;
const SRGB_GAMMA: f64 = 2.4;
const LUMA_RED: f64 = 0.2126;
const LUMA_GREEN: f64 = 0.7152;
const LUMA_BLUE: f64 = 0.0722;
const CONTRAST_OFFSET: f64 = 0.05;
/// Largest value of one colour channel.
const CHANNEL_MAX: f64 = 255.0;
const WIDTH: u32 = 840;
const MARGIN: u32 = 16;
const FONT_FAMILY: &str = "ui-monospace, Menlo, Consolas, 'DejaVu Sans Mono', monospace";
/// Width of a character in 1/100 em (RR-237, 9.2: 0.62 em, unverified).
const WIDTH_FACTOR_PERCENT: u32 = 62;
const MIN_FONT_SIZE: u32 = 12;
const TITLE_SIZE: u32 = 18;
const BODY_SIZE: u32 = 13;
const SMALL_SIZE: u32 = 12;
const TITLE_Y: u32 = 34;
const MEASURE_Y: u32 = 56;
const LEGEND_Y: u32 = 78;
const SAMPLE_SIZE: u32 = 12;
const SAMPLE_TOP_OFFSET: u32 = 11;
const SAMPLE_TEXT_GAP: u32 = 6;
const LEGEND_ITEM_GAP: u32 = 24;
const WHOLE_BAR_Y: u32 = 92;
const WHOLE_BAR_HEIGHT: u32 = 20;
const WHOLE_WORDS_Y: u32 = 132;
const HEADER_Y: u32 = 162;
const FIRST_ROW_Y: u32 = 184;
const ROW_PITCH: u32 = 22;
const AREA_BAR_X: u32 = 286;
const AREA_BAR_WIDTH: u32 = 226;
const AREA_BAR_HEIGHT: u32 = 12;
const AREA_BAR_TOP_OFFSET: u32 = 11;
/// Width of the name column: 32 characters x 13 px x 0.62, rounded up.
const NAME_COLUMN_WIDTH: u32 = 258;
const NUMBER_COLUMN_WIDTH: u32 = 60;
/// Right edges of the five number columns: ported, partly, not yet, no task, total.
const COLUMN_EDGES: [u32; 5] = [584, 644, 704, 764, 824];
const COLUMN_WORDS: [&str; 5] = ["ported", "partly", "not yet", "no task", "total"];
const BAR_GAP: u32 = 2;
const MIN_SEGMENT: u32 = 2;
const MAX_SVG_BYTES: usize = 65536;

const COLOR_PANEL: &str = "#ffffff";
const COLOR_PANEL_BORDER: &str = "#d1d9e0";
const COLOR_TEXT: &str = "#1f2328";
const COLOR_TEXT_SECOND: &str = "#59636e";
const COLOR_OUTLINE: &str = "#59636e";
const COLOR_PORTED: &str = "#1f6fd1";
const COLOR_PARTLY: &str = "#00876c";
const COLOR_NO_TASK: &str = "#6e7781";

const TITLE_TEXT: &str = "Port of RTKLIB-EX v2.5.1 to Rust";
const MEASURE_TEXT: &str =
    "Count: C function definitions, commit 62d4677. A full bar is all C functions of its row.";
const LEGEND_WORDS: [&str; 4] = ["Ported", "Partly ported", "Not ported yet", "No task"];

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
}

impl Row {
    fn id(&self) -> String {
        format!("{}:{} {}", self.c_file, self.line, self.function)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    ported: u32,
    partly: u32,
    not_yet: u32,
    no_task: u32,
}

impl Counts {
    fn total(&self) -> u32 {
        self.ported + self.partly + self.not_yet + self.no_task
    }

    fn add(&mut self, status: &str) {
        match status {
            STATUS_DONE => self.ported += 1,
            STATUS_PARTLY => self.partly += 1,
            STATUS_PLANNED | STATUS_NEW => self.not_yet += 1,
            STATUS_OUT => self.no_task += 1,
            _ => {}
        }
    }

    fn as_array(&self) -> [u32; SEGMENTS] {
        [self.ported, self.partly, self.not_yet, self.no_task]
    }

    fn words(&self) -> String {
        format!(
            "{} ported, {} partly, {} not yet, {} no task, of {} C functions",
            self.ported,
            self.partly,
            self.not_yet,
            self.no_task,
            self.total()
        )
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

/// PM-D1 to PM-D7 on the data file text.
fn check_data(text: &str, src: &mut Sources) -> (Vec<Row>, Vec<String>) {
    let rows = match parse_rows(text) {
        Ok(rows) => rows,
        Err(bad) => return (Vec::new(), bad),
    };
    let mut bad = check_table(&rows);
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
// Counts
// ---------------------------------------------------------------------------------

fn count_rows(rows: &[Row]) -> (Counts, BTreeMap<String, Counts>) {
    let mut all = Counts::default();
    let mut by_area: BTreeMap<String, Counts> = BTreeMap::new();
    for r in rows {
        all.add(&r.status);
        by_area.entry(r.area.clone()).or_default().add(&r.status);
    }
    (all, by_area)
}

// ---------------------------------------------------------------------------------
// Picture
// ---------------------------------------------------------------------------------

/// Estimated width of a text: characters x font size x factor, rounded up (RR-237, PM-S8).
fn text_width(chars: usize, size: u32) -> u32 {
    let chars = u32::try_from(chars).unwrap_or(u32::MAX);
    (chars * size * WIDTH_FACTOR_PERCENT).div_ceil(PERCENT)
}

/// The widths of the segments of a bar; a count of 0 gets no segment. The segments and
/// the gaps between filled segments fill `width` exactly; a count above 0 gets at least
/// `MIN_SEGMENT`. The rest after the rounding goes to the longest segment.
fn split_bar(width: u32, counts: [u32; SEGMENTS]) -> [u32; SEGMENTS] {
    let filled = counts.iter().filter(|&&c| c > 0).count() as u32;
    let total: u64 = counts.iter().map(|&c| u64::from(c)).sum();
    let mut out = [0u32; SEGMENTS];
    if filled == 0 || total == 0 {
        return out;
    }
    let available = width - BAR_GAP * (filled - 1);
    for (w, &c) in out.iter_mut().zip(&counts) {
        if c > 0 {
            let share = (u64::from(available) * u64::from(c) / total) as u32;
            *w = share.max(MIN_SEGMENT);
        }
    }
    let sum: u32 = out.iter().sum();
    let longest = (0..SEGMENTS)
        .rev()
        .max_by_key(|&i| out[i])
        .expect("PM-S6 a bar has segments");
    out[longest] = out[longest] + available - sum;
    out
}

#[derive(Clone, Debug, PartialEq)]
struct Text {
    x: u32,
    y: u32,
    size: u32,
    end: bool,
    bold: bool,
    fill: &'static str,
    content: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RectKind {
    Panel,
    Sample,
    Segment,
    Outline,
}

#[derive(Clone, Debug, PartialEq)]
struct Rect {
    kind: RectKind,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    fill: &'static str,
    stroke: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
enum Elem {
    Text(Text),
    Rect(Rect),
}

fn txt(x: u32, y: u32, size: u32, fill: &'static str, content: &str) -> Text {
    Text {
        x,
        y,
        size,
        end: false,
        bold: false,
        fill,
        content: content.to_string(),
    }
}

fn height_for(areas: usize) -> u32 {
    HEADER_Y + ROW_PITCH * areas as u32 + MARGIN
}

/// Draws a bar: panel-colour box with the outline on top, and the segments.
fn push_bar(elems: &mut Vec<Elem>, x: u32, y: u32, w: u32, h: u32, counts: &Counts) {
    let widths = split_bar(w, counts.as_array());
    let fills = [COLOR_PORTED, COLOR_PARTLY, COLOR_PANEL, COLOR_NO_TASK];
    let mut at = x;
    let mut first = true;
    for (width, fill) in widths.iter().zip(fills) {
        if *width == 0 {
            continue;
        }
        if !first {
            at += BAR_GAP;
        }
        first = false;
        elems.push(Elem::Rect(Rect {
            kind: RectKind::Segment,
            x: at,
            y,
            w: *width,
            h,
            fill,
            stroke: None,
        }));
        at += width;
    }
    elems.push(Elem::Rect(Rect {
        kind: RectKind::Outline,
        x,
        y,
        w,
        h,
        fill: "none",
        stroke: Some(COLOR_OUTLINE),
    }));
}

/// The elements of the picture in file order (RR-237, PM-S5, PM-S6).
fn layout(whole: &Counts, areas: &BTreeMap<String, Counts>) -> Vec<Elem> {
    let height = height_for(areas.len());
    let mut e: Vec<Elem> = Vec::new();
    e.push(Elem::Rect(Rect {
        kind: RectKind::Panel,
        x: 0,
        y: 0,
        w: WIDTH,
        h: height,
        fill: COLOR_PANEL,
        stroke: Some(COLOR_PANEL_BORDER),
    }));
    let mut title = txt(MARGIN, TITLE_Y, TITLE_SIZE, COLOR_TEXT, TITLE_TEXT);
    title.bold = true;
    e.push(Elem::Text(title));
    e.push(Elem::Text(txt(
        MARGIN,
        MEASURE_Y,
        SMALL_SIZE,
        COLOR_TEXT_SECOND,
        MEASURE_TEXT,
    )));
    // Legend: a colour sample and its name, left to right.
    let sample_fills = [COLOR_PORTED, COLOR_PARTLY, COLOR_PANEL, COLOR_NO_TASK];
    let mut x = MARGIN;
    for (word, fill) in LEGEND_WORDS.iter().zip(sample_fills) {
        e.push(Elem::Rect(Rect {
            kind: RectKind::Sample,
            x,
            y: LEGEND_Y - SAMPLE_TOP_OFFSET,
            w: SAMPLE_SIZE,
            h: SAMPLE_SIZE,
            fill,
            stroke: Some(COLOR_OUTLINE),
        }));
        let name_x = x + SAMPLE_SIZE + SAMPLE_TEXT_GAP;
        e.push(Elem::Text(txt(
            name_x, LEGEND_Y, SMALL_SIZE, COLOR_TEXT, word,
        )));
        x = name_x + text_width(word.len(), SMALL_SIZE) + LEGEND_ITEM_GAP;
    }
    push_bar(
        &mut e,
        MARGIN,
        WHOLE_BAR_Y,
        WIDTH - 2 * MARGIN,
        WHOLE_BAR_HEIGHT,
        whole,
    );
    e.push(Elem::Text(txt(
        MARGIN,
        WHOLE_WORDS_Y,
        BODY_SIZE,
        COLOR_TEXT,
        &whole.words(),
    )));
    e.push(Elem::Text(txt(
        MARGIN,
        HEADER_Y,
        SMALL_SIZE,
        COLOR_TEXT_SECOND,
        "Area",
    )));
    for (word, edge) in COLUMN_WORDS.iter().zip(COLUMN_EDGES) {
        let mut t = txt(edge, HEADER_Y, SMALL_SIZE, COLOR_TEXT_SECOND, word);
        t.end = true;
        e.push(Elem::Text(t));
    }
    for (i, (name, c)) in areas.iter().enumerate() {
        let y = FIRST_ROW_Y + ROW_PITCH * i as u32;
        e.push(Elem::Text(txt(MARGIN, y, BODY_SIZE, COLOR_TEXT, name)));
        push_bar(
            &mut e,
            AREA_BAR_X,
            y - AREA_BAR_TOP_OFFSET,
            AREA_BAR_WIDTH,
            AREA_BAR_HEIGHT,
            c,
        );
        let numbers = [c.ported, c.partly, c.not_yet, c.no_task, c.total()];
        for (n, edge) in numbers.iter().zip(COLUMN_EDGES) {
            let mut t = txt(edge, y, BODY_SIZE, COLOR_TEXT, &n.to_string());
            t.end = true;
            e.push(Elem::Text(t));
        }
    }
    e
}

/// Escapes the three characters of XML text (RR-237, PM-T6).
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn alt_text(whole: &Counts) -> String {
    format!("{TITLE_TEXT}: {}", whole.words())
}

/// The bytes of the picture.
fn render_svg(whole: &Counts, areas: &BTreeMap<String, Counts>) -> String {
    let height = height_for(areas.len());
    let mut s = String::new();
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">"
    );
    let _ = writeln!(s, "<title>{}</title>", xml_escape(&alt_text(whole)));
    let _ = writeln!(s, "<g font-family=\"{FONT_FAMILY}\">");
    for el in layout(whole, areas) {
        match el {
            Elem::Rect(r) => {
                let _ = write!(
                    s,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"",
                    r.x, r.y, r.w, r.h, r.fill
                );
                if let Some(stroke) = r.stroke {
                    let _ = write!(s, " stroke=\"{stroke}\"");
                }
                if r.kind == RectKind::Panel {
                    let _ = write!(s, " rx=\"{PANEL_RADIUS}\"");
                }
                let _ = writeln!(s, "/>");
            }
            Elem::Text(t) => {
                let _ = write!(
                    s,
                    "<text x=\"{}\" y=\"{}\" font-size=\"{}\"",
                    t.x, t.y, t.size
                );
                if t.end {
                    let _ = write!(s, " text-anchor=\"end\"");
                }
                if t.bold {
                    let _ = write!(s, " font-weight=\"bold\"");
                }
                let _ = writeln!(s, " fill=\"{}\">{}</text>", t.fill, xml_escape(&t.content));
            }
        }
    }
    let _ = writeln!(s, "</g>");
    let _ = writeln!(s, "</svg>");
    s
}

// --- contrast (WCAG 2.1) -----------------------------------------------------------

fn hex_channel(color: &str, i: usize) -> f64 {
    let v = u8::from_str_radix(&color[1 + 2 * i..3 + 2 * i], 16).expect("PM-S7 a hex colour");
    let c = f64::from(v) / CHANNEL_MAX;
    if c <= SRGB_LINEAR_LIMIT {
        c / SRGB_LINEAR_DIVISOR
    } else {
        ((c + SRGB_OFFSET) / SRGB_SCALE).powf(SRGB_GAMMA)
    }
}

/// Relative luminance, WCAG 2.1.
fn luminance(color: &str) -> f64 {
    LUMA_RED * hex_channel(color, 0)
        + LUMA_GREEN * hex_channel(color, 1)
        + LUMA_BLUE * hex_channel(color, 2)
}

/// Contrast ratio, WCAG 2.1.
fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + CONTRAST_OFFSET) / (lo + CONTRAST_OFFSET)
}

/// Contrast rules PM-S7.
fn check_contrast() -> Vec<String> {
    let mut bad = Vec::new();
    for color in [COLOR_TEXT, COLOR_TEXT_SECOND] {
        if contrast(color, COLOR_PANEL) < TEXT_CONTRAST_MIN {
            bad.push(format!(
                "PM-S7 text colour {color} is below {TEXT_CONTRAST_MIN}:1"
            ));
        }
    }
    for color in [COLOR_OUTLINE, COLOR_PORTED, COLOR_PARTLY, COLOR_NO_TASK] {
        if contrast(color, COLOR_PANEL) < GRAPHIC_CONTRAST_MIN {
            bad.push(format!(
                "PM-S7 graphic colour {color} is below {GRAPHIC_CONTRAST_MIN}:1"
            ));
        }
    }
    bad
}

// --- fit (PM-S8) -----------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct BoxArea {
    x0: u32,
    y0: i64,
    x1: u32,
    y1: i64,
}

fn text_box(t: &Text) -> BoxArea {
    let w = text_width(t.content.len(), t.size);
    let x0 = if t.end { t.x.saturating_sub(w) } else { t.x };
    BoxArea {
        x0,
        y0: i64::from(t.y) - i64::from(t.size),
        x1: x0 + w,
        y1: i64::from(t.y) + i64::from(t.size / TEXT_DEPTH_DIVISOR),
    }
}

fn rect_box(r: &Rect) -> BoxArea {
    BoxArea {
        x0: r.x,
        y0: i64::from(r.y),
        x1: r.x + r.w,
        y1: i64::from(r.y + r.h),
    }
}

fn overlap(a: &BoxArea, b: &BoxArea) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// PM-S8 on the elements.
fn check_fit(elems: &[Elem], areas: usize) -> Vec<String> {
    let mut bad = Vec::new();
    let height = height_for(areas);
    let inner = (MARGIN, WIDTH - MARGIN);
    let mut boxes: Vec<(String, BoxArea)> = Vec::new();
    for el in elems {
        match el {
            Elem::Text(t) => {
                let b = text_box(t);
                let what = format!("text `{}`", t.content);
                if t.size < MIN_FONT_SIZE {
                    bad.push(format!(
                        "PM-S8 {what}: font size {} is below {MIN_FONT_SIZE}",
                        t.size
                    ));
                }
                if b.x0 < inner.0 || b.x1 > inner.1 || b.y0 < 0 || b.y1 > i64::from(height) {
                    bad.push(format!("PM-S8 {what}: outside the inner picture"));
                }
                boxes.push((what, b));
            }
            Elem::Rect(r) => {
                if matches!(r.kind, RectKind::Outline | RectKind::Sample) {
                    let b = rect_box(r);
                    let what = format!("{:?} at {},{}", r.kind, r.x, r.y);
                    if b.x0 < inner.0 || b.x1 > inner.1 || b.y0 < 0 || b.y1 > i64::from(height) {
                        bad.push(format!("PM-S8 {what}: outside the inner picture"));
                    }
                    boxes.push((what, b));
                }
            }
        }
    }
    for (i, (na, a)) in boxes.iter().enumerate() {
        for (nb, b) in &boxes[i + 1..] {
            if overlap(a, b) {
                bad.push(format!("PM-S8 {na} overlaps {nb}"));
            }
        }
    }
    let name_limit = text_width(AREA_LENGTH_LIMIT, BODY_SIZE);
    if name_limit > NAME_COLUMN_WIDTH {
        bad.push(format!(
            "PM-S8 the area length limit needs {name_limit} px, the column has {NAME_COLUMN_WIDTH}"
        ));
    }
    // Header words and numbers inside the width of their column.
    for el in elems {
        if let Elem::Text(t) = el
            && t.end
        {
            let w = text_width(t.content.len(), t.size);
            if w > NUMBER_COLUMN_WIDTH {
                bad.push(format!(
                    "PM-S8 text `{}` needs {w} px, the column has {NUMBER_COLUMN_WIDTH}",
                    t.content
                ));
            }
        }
    }
    // The bar column lies between the name column and the first number column.
    let bar_end = AREA_BAR_X + AREA_BAR_WIDTH;
    if AREA_BAR_X < MARGIN + NAME_COLUMN_WIDTH || bar_end > COLUMN_EDGES[0] - NUMBER_COLUMN_WIDTH {
        bad.push(
            "PM-S8 the bar column does not lie between the name and number columns".to_string(),
        );
    }
    bad
}

/// PM-S2, PM-S3, PM-S4 and PM-S5 on the rendered text.
fn check_svg_text(svg: &str, whole: &Counts, areas: usize) -> Vec<String> {
    let mut bad = Vec::new();
    let height = height_for(areas);
    if !svg.is_ascii() || svg.contains('\r') || !svg.ends_with('\n') {
        bad.push("PM-S2 the picture must be ASCII with LF and end with LF".to_string());
    }
    if svg.len() > MAX_SVG_BYTES {
        bad.push(format!(
            "PM-S2 the picture has {} bytes, more than {MAX_SVG_BYTES}",
            svg.len()
        ));
    }
    let head = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n<title>{}</title>\n",
        xml_escape(&alt_text(whole))
    );
    if !svg.starts_with(&head) {
        bad.push("PM-S2 the root element or the title is wrong".to_string());
    }
    for banned in [
        "<script",
        "<style",
        "<foreignObject",
        "<image",
        "<tspan",
        "href",
        "url(",
        "@import",
    ] {
        if svg.contains(banned) {
            bad.push(format!("PM-S3 the picture contains `{banned}`"));
        }
    }
    if svg.contains(" on")
        && svg
            .split_whitespace()
            .any(|w| w.starts_with("on") && w.contains('='))
    {
        bad.push("PM-S3 the picture has an event attribute".to_string());
    }
    for line in svg.lines().filter(|l| l.contains("font-family")) {
        let value = line
            .split("font-family=\"")
            .nth(1)
            .and_then(|v| v.split('"').next());
        if !value.is_some_and(|v| v.ends_with("monospace")) {
            bad.push("PM-S3 a font-family does not end with monospace".to_string());
        }
    }
    let text_lines = svg.lines().filter(|l| l.starts_with("<text ")).count();
    if text_lines != svg.matches("<text").count() {
        bad.push("PM-S5 a text element is not on its own line".to_string());
    }
    for line in svg.lines().filter(|l| l.starts_with("<text ")) {
        let ok = line.starts_with("<text x=\"")
            && line.contains("\" y=\"")
            && line.contains(" font-size=\"")
            && line.ends_with("</text>")
            && line.matches('<').count() == 2;
        if !ok {
            bad.push(format!("PM-S5 a text element has the wrong form: {line}"));
        }
    }
    // No date and no time (PM-S4): four digits, a minus, two digits.
    let b = svg.as_bytes();
    if b.windows(DATE_PATTERN_LEN).any(|w| {
        w[..YEAR_DIGITS].iter().all(u8::is_ascii_digit)
            && w[YEAR_DIGITS] == b'-'
            && w[YEAR_DIGITS + 1..].iter().all(u8::is_ascii_digit)
    }) {
        bad.push("PM-S4 the picture holds a date".to_string());
    }
    bad
}

/// PM-S5 order of the legend and the whole-port words on the elements, PM-S6 fill of the
/// bars and PM-S9 numbers against the counts.
fn check_layout(elems: &[Elem], whole: &Counts, areas: &BTreeMap<String, Counts>) -> Vec<String> {
    let mut bad = Vec::new();
    let texts: Vec<&Text> = elems
        .iter()
        .filter_map(|e| if let Elem::Text(t) = e { Some(t) } else { None })
        .collect();
    let mut expected: Vec<String> = vec![TITLE_TEXT.to_string(), MEASURE_TEXT.to_string()];
    expected.extend(LEGEND_WORDS.iter().map(|w| w.to_string()));
    expected.push(whole.words());
    expected.push("Area".to_string());
    expected.extend(COLUMN_WORDS.iter().map(|w| w.to_string()));
    for (name, c) in areas {
        expected.push(name.clone());
        expected
            .extend([c.ported, c.partly, c.not_yet, c.no_task, c.total()].map(|n| n.to_string()));
    }
    let got: Vec<String> = texts.iter().map(|t| t.content.clone()).collect();
    if got != expected {
        bad.push("PM-S5 the texts are not the expected texts in the expected order".to_string());
    }
    // Number texts: x of the header word of the column, y of the area name (PM-S9).
    let digit_texts = texts
        .iter()
        .filter(|t| t.content.bytes().all(|b| b.is_ascii_digit()))
        .count();
    if digit_texts != NUMBER_COLUMNS * areas.len() {
        bad.push(format!(
            "PM-S9 {digit_texts} texts hold only digits, expected {}",
            NUMBER_COLUMNS * areas.len()
        ));
    }
    // PM-S6: the segments of each bar fill it exactly.
    let mut bars: Vec<(&Rect, Vec<&Rect>)> = Vec::new();
    let mut pending: Vec<&Rect> = Vec::new();
    for e in elems {
        if let Elem::Rect(r) = e {
            match r.kind {
                RectKind::Segment => pending.push(r),
                RectKind::Outline => bars.push((r, std::mem::take(&mut pending))),
                _ => {}
            }
        }
    }
    if bars.len() != areas.len() + 1 {
        bad.push(format!(
            "PM-S6 {} bars, expected {}",
            bars.len(),
            areas.len() + 1
        ));
    }
    for (outline, segments) in &bars {
        let used: u32 = segments.iter().map(|s| s.w).sum::<u32>()
            + BAR_GAP * segments.len().saturating_sub(1) as u32;
        if used != outline.w || segments.iter().any(|s| s.w < MIN_SEGMENT) {
            bad.push(format!(
                "PM-S6 the bar at {},{} is not filled exactly",
                outline.x, outline.y
            ));
        }
        if segments
            .iter()
            .any(|s| s.y != outline.y || s.h != outline.h)
        {
            bad.push(format!(
                "PM-S6 a segment of the bar at {},{} has the wrong height",
                outline.x, outline.y
            ));
        }
    }
    bad
}

/// PM-S10: each header word and number text stands at the right edge of its column,
/// each number has the y of its area name, and each area bar lies inside the vertical
/// extent of the text box of its area name.
fn check_columns(elems: &[Elem]) -> Vec<String> {
    let mut bad = Vec::new();
    let texts: Vec<&Text> = elems
        .iter()
        .filter_map(|e| if let Elem::Text(t) = e { Some(t) } else { None })
        .collect();
    for (word, edge) in COLUMN_WORDS.iter().zip(COLUMN_EDGES) {
        let ok = texts
            .iter()
            .any(|t| t.content == *word && t.y == HEADER_Y && t.end && t.x == edge);
        if !ok {
            bad.push(format!(
                "PM-S10 the header word `{word}` is not at x {edge}, y {HEADER_Y}"
            ));
        }
    }
    let below_header = |t: &&&Text| t.y > HEADER_Y;
    let names: Vec<&Text> = texts
        .iter()
        .filter(below_header)
        .filter(|t| t.x == MARGIN && !t.end)
        .copied()
        .collect();
    let numbers: Vec<&Text> = texts
        .iter()
        .filter(below_header)
        .filter(|t| t.end)
        .copied()
        .collect();
    let bars: Vec<&Rect> = elems
        .iter()
        .filter_map(|e| match e {
            Elem::Rect(r) if r.kind == RectKind::Outline && r.x == AREA_BAR_X => Some(r),
            _ => None,
        })
        .collect();
    if numbers.len() != NUMBER_COLUMNS * names.len() || bars.len() != names.len() {
        bad.push("PM-S10 the rows do not have a name, a bar and the numbers".to_string());
        return bad;
    }
    for (i, name) in names.iter().enumerate() {
        let row = &numbers[i * NUMBER_COLUMNS..(i + 1) * NUMBER_COLUMNS];
        for (number, edge) in row.iter().zip(COLUMN_EDGES) {
            if number.x != edge || number.y != name.y {
                bad.push(format!(
                    "PM-S10 a number of `{}` is at x {}, y {}, expected x {edge}, y {}",
                    name.content, number.x, number.y, name.y
                ));
            }
        }
        let b = text_box(name);
        let r = rect_box(bars[i]);
        if r.y0 < b.y0 || r.y1 > b.y1 {
            bad.push(format!(
                "PM-S10 the bar of `{}` is outside the vertical extent of its name",
                name.content
            ));
        }
    }
    bad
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

/// The text between the two marker lines of the README (RR-237, PM-R2, A3.3).
fn readme_block(rows: &[Row], whole: &Counts, areas: usize) -> String {
    let files: BTreeSet<&str> = rows.iter().map(|r| r.c_file.as_str()).collect();
    let questions = rows.iter().filter(|r| !r.question.is_empty()).count();
    let mut s = String::new();
    // The image line: `!` and `[alt](path)`, one line, nothing between them.
    let _ = writeln!(s, "![{}]({SVG_FILE})", alt_text(whole));
    s.push('\n');
    s.push_str(&wrap(
        &format!(
            "Picture counts C function definitions of RTKLIB-EX v2.5.1 (commit 62d4677) per area. Status of each function: `{DATA_FILE}`."
        ),
        README_WRAP,
        "",
        "",
    ));
    s.push('\n');
    let _ = writeln!(s, "{README_DETAILS_OPEN}");
    let _ = writeln!(s, "{README_SUMMARY}");
    s.push('\n');
    s.push_str(&wrap(
        &format!(
            "Reference of this port: RTKLIB-EX v2.5.1. Picture counts its {} function definitions in {} files, {} areas. Top bar: whole port. Each table bar: one area. Full bar length: all C functions of its row. A test makes picture and this text from the data file.",
            whole.total(),
            files.len(),
            areas
        ),
        README_WRAP,
        "",
        "",
    ));
    s.push('\n');
    let items = [
        format!(
            "Ported ({}, `Done` in data file): Rust code in a library crate does the work of the C function. Named test (column `check`) checks result against output of C program built from reference commit, C unit test (`test/utest`), or cited standard. Some tests need receiver logs not in repo; their names start with `local_`. Port differs from C on purpose in a case its checks do not have, or inside stated tolerance of a check: column `note` names the known difference.",
            whole.ported
        ),
        format!(
            "Partly ported ({}, `Partly`): Rust code does part of the work, or all of it without named check. Column `note`: what is missing.",
            whole.partly
        ),
        format!(
            "Not ported yet ({}, `Planned` or `New`): data file does not count the work as ported. Rust code for a part can exist without check; column `note` says so where known.",
            whole.not_yet
        ),
        format!(
            "No task ({}, `Out`): port has no task for it. Column `note`: reason, for example dead code or stub in C, or job Rust does by itself. For {} of them a project question is still open (column `question`).",
            whole.no_task, questions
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

/// PM-R1: the Status heading is line 7, line 8 is empty and line 9 is the begin marker; after
/// the end marker stands exactly one empty line, then the heading of the next section.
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
    check_block_lines(readme)?;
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
    let (rows, mut bad) = check_data(&data, &mut src);
    assert!(
        bad.is_empty(),
        "{}\nPM-D1 to PM-D7: {DATA_FILE} breaks {} rule(s)",
        bad.join("\n"),
        bad.len()
    );
    let (whole, areas) = count_rows(&rows);
    let elems = layout(&whole, &areas);
    bad.extend(check_contrast());
    bad.extend(check_fit(&elems, areas.len()));
    bad.extend(check_layout(&elems, &whole, &areas));
    bad.extend(check_columns(&elems));
    let svg = render_svg(&whole, &areas);
    bad.extend(check_svg_text(&svg, &whole, areas.len()));
    assert!(
        bad.is_empty(),
        "{}\nPM-S1 to PM-S10: the picture breaks {} rule(s)",
        bad.join("\n"),
        bad.len()
    );

    let block = readme_block(&rows, &whole, areas.len());
    let readme = read(README_FILE);
    let new_readme = replace_block(&readme, &block).unwrap_or_else(|e| panic!("PM-R1 {e}"));
    if update {
        std::fs::write(root().join(SVG_FILE), &svg).expect("PM-T2 cannot write the picture");
        std::fs::write(root().join(README_FILE), &new_readme)
            .expect("PM-T2 cannot write the README");
        return;
    }
    let stored_svg = std::fs::read_to_string(root().join(SVG_FILE)).unwrap_or_default();
    assert!(
        stored_svg == svg,
        "PM-S1 {SVG_FILE} differs from the picture made from {DATA_FILE}; run: {UPDATE_COMMAND}"
    );
    assert!(
        readme == new_readme,
        "PM-R1 the block of {README_FILE} differs from the text made from {DATA_FILE}; run: {UPDATE_COMMAND}"
    );
}

// ---------------------------------------------------------------------------------
// Unit tests of the helpers (RR-237, PM-T6)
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
    fn wcag_values() {
        // WCAG 2.1 values of the task record, section 3.
        assert!((contrast("#000000", "#ffffff") - 21.0).abs() < 1e-9);
        assert!((contrast("#ffffff", "#ffffff") - 1.0).abs() < 1e-9);
        assert!((contrast("#767676", "#ffffff") - 4.54).abs() < 0.01);
        assert!((contrast("#1f6fd1", "#ffffff") - 4.938).abs() < 0.001);
        assert!(check_contrast().is_empty());
    }

    #[test]
    fn bar_split_fills_exactly() {
        // The counts of the whole port at the time of the task; any counts fill the bar.
        for width in [AREA_BAR_WIDTH, WIDTH - 2 * MARGIN] {
            for counts in [
                [166, 50, 1285, 228],
                [1, 0, 0, 500],
                [0, 0, 0, 7],
                [3, 1, 1, 1],
            ] {
                let w = split_bar(width, counts);
                let filled = counts.iter().filter(|&&c| c > 0).count() as u32;
                let used: u32 = w.iter().sum::<u32>() + BAR_GAP * filled.saturating_sub(1);
                assert_eq!(used, width, "{counts:?}");
                for (c, w) in counts.iter().zip(w) {
                    assert_eq!(*c > 0, w >= MIN_SEGMENT, "{counts:?}");
                }
            }
        }
        assert!(split_bar(AREA_BAR_WIDTH, [166, 50, 1285, 228])[3] > 0);
        // A count of 1 among 5000 still gets the minimum width.
        assert_eq!(split_bar(AREA_BAR_WIDTH, [1, 0, 0, 5000])[0], MIN_SEGMENT);
    }

    #[test]
    fn width_estimate_rounds_up() {
        // 7 characters at 12 px with 0.62 em: 52.08, rounded up to 53.
        assert_eq!(text_width(7, 12), 53);
        assert_eq!(text_width(AREA_LENGTH_LIMIT, BODY_SIZE), NAME_COLUMN_WIDTH);
    }

    #[test]
    fn xml_escape_three_characters() {
        assert_eq!(xml_escape("a&b<c>d"), "a&amp;b&lt;c&gt;d");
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
        let this = "crates/rtklib2/tests/port_map.rs::wcag_values";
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
        let one = format!("{head}\nsrc/a.c\t1\tf\tA\tOut\t\t\t\t\tn\n");
        assert_eq!(parse_rows(&one).unwrap().len(), 1);
        let rows = parse_rows(&format!(
            "{head}\nsrc/b.c\t1\tf\tA\tOut\t\t\t\t\tn\nsrc/a.c\t1\tf\tA\tOut\t\t\t\t\tn\n"
        ))
        .unwrap();
        assert!(check_table(&rows).iter().any(|m| m.contains("not sorted")));
    }

    /// A README text of PM-R1 form: six lines, the Status heading, an empty line, the block,
    /// one empty line and the next heading.
    fn readme_of_form() -> String {
        format!(
            "1\n2\n3\n4\n5\n6\n{README_STATUS_HEADING}\n\n{README_BEGIN}\nold\n{README_END}\n\n{README_NEXT_HEADING}\n"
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
        // The same four faults stop the replace function.
        for text in [&a, &b, &c, &d] {
            assert!(replace_block(text, "new\n").is_err());
        }
    }

    #[test]
    fn picture_rules_on_made_up_counts() {
        let mut areas = BTreeMap::new();
        areas.insert(
            "First area".to_string(),
            Counts {
                ported: 3,
                partly: 1,
                not_yet: 0,
                no_task: 2,
            },
        );
        areas.insert(
            "Second & third".to_string(),
            Counts {
                ported: 0,
                partly: 0,
                not_yet: 5,
                no_task: 0,
            },
        );
        let whole = Counts {
            ported: 3,
            partly: 1,
            not_yet: 5,
            no_task: 2,
        };
        let elems = layout(&whole, &areas);
        assert_eq!(check_fit(&elems, 2), Vec::<String>::new());
        assert_eq!(check_layout(&elems, &whole, &areas), Vec::<String>::new());
        let svg = render_svg(&whole, &areas);
        assert_eq!(check_svg_text(&svg, &whole, 2), Vec::<String>::new());
        assert!(svg.contains("Second &amp; third"));
        // A text made too long fails the fit rule.
        let mut long = elems.clone();
        if let Some(Elem::Text(t)) = long
            .iter_mut()
            .find(|e| matches!(e, Elem::Text(t) if t.content == "Area"))
        {
            t.content = "x".repeat(200);
        }
        assert!(!check_fit(&long, 2).is_empty());
    }

    #[test]
    fn column_rule_finds_shifted_layout() {
        let mut areas = BTreeMap::new();
        areas.insert(
            "First area".to_string(),
            Counts {
                ported: 3,
                partly: 1,
                not_yet: 0,
                no_task: 2,
            },
        );
        let whole = Counts {
            ported: 3,
            partly: 1,
            not_yet: 0,
            no_task: 2,
        };
        let elems = layout(&whole, &areas);
        assert_eq!(check_columns(&elems), Vec::<String>::new());
        let number = |e: &Elem| matches!(e, Elem::Text(t) if t.end && t.y > HEADER_Y);
        // A number 1 px off its column.
        let mut off_x = elems.clone();
        if let Some(Elem::Text(t)) = off_x.iter_mut().find(|e| number(e)) {
            t.x += 1;
        }
        assert!(!check_columns(&off_x).is_empty());
        // A number 1 px off its row.
        let mut off_y = elems.clone();
        if let Some(Elem::Text(t)) = off_y.iter_mut().find(|e| number(e)) {
            t.y += 1;
        }
        assert!(!check_columns(&off_y).is_empty());
        // An area bar outside the text box of its name.
        let mut off_bar = elems.clone();
        if let Some(Elem::Rect(r)) = off_bar.iter_mut().find(
            |e| matches!(e, Elem::Rect(r) if r.kind == RectKind::Outline && r.x == AREA_BAR_X),
        ) {
            r.y += ROW_PITCH;
        }
        assert!(!check_columns(&off_bar).is_empty());
        // A header word 1 px off its column.
        let mut off_head = elems.clone();
        if let Some(Elem::Text(t)) = off_head
            .iter_mut()
            .find(|e| matches!(e, Elem::Text(t) if t.content == "partly"))
        {
            t.x += 1;
        }
        assert!(!check_columns(&off_head).is_empty());
    }
}
