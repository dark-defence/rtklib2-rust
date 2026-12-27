//! The reader of the local record file.
//!
//! The file `testdata-local/reference/local-record.txt` holds the sizes, the SHA-256
//! values and the counts of the local files. Its format is in section 10 of
//! `testdata/reference/commands.txt` ("Local record file"); the scripts that write it are
//! in `testdata-local/reference/data-sets.txt`.
//!
//! This module prints nothing except the location line that the panic hook of
//! `quiet_panics` writes and the status lines of `run_each_set`, and it never puts the
//! text of a line, a size, a hash or a count into an error text: an error names a rule
//! id (P1, P2 or P4 to P11) and a line number, so a failing local test cannot leak a
//! value of the record. The types of this module derive no `Debug` for the same reason.
//!
//! The data sets come from the record: `set_names` lists the blocks named `local_set_`
//! and one or more digits, and `run_sets` runs a check on each of them.
//!
//! It also owns the order of the systems in the counts of the record
//! (`RECORD_SYSTEM_ORDER`).

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, Location, catch_unwind};
use std::path::{Path, PathBuf};

use rtklib2_core::sat::System;

/// Path of the record file inside the local test data folder.
pub const LOCAL_RECORD: &str = "reference/local-record.txt";

/// Ids of the counts of each data set and the number of values of each (the ids and the
/// record script are in `testdata-local/reference/data-sets.txt`; the number of values is
/// the one that the script writes for each id).
pub const DATA_SET_COUNTS: [(&str, usize); 19] = [
    ("N01", 2),
    ("N02", 7),
    ("N03", 7),
    ("N04", 1),
    ("N05", 7),
    ("N06", 2),
    ("N07", 2),
    ("N08", 7),
    ("N09", 2),
    ("N10", 9),
    ("N11", 5),
    ("N12", 5),
    ("N13", 7),
    ("N14", 7),
    ("N15", 7),
    ("N16", 3),
    ("N17", 7),
    ("N18", 7),
    ("N19", 7),
];

/// Ids of the counts of each second block and the number of values of each (M01 with 2
/// values, M02 to M05 with 7 values, the ids of the counts of that block in
/// `testdata-local/reference/data-sets.txt`).
pub const DATA_SET_B_COUNTS: [(&str, usize); 5] =
    [("M01", 2), ("M02", 7), ("M03", 7), ("M04", 7), ("M05", 7)];

/// End of the name of a block of a live RTK set: `local_set_`, digits and this.
pub const RTK_SUFFIX: &str = "_rtk";

/// The number of values of each of the counts R04 to R11 of an RTK block: the solution
/// lines of each quality, and last the epochs without a line.
pub const RTK_RUN_COUNT_VALUES: usize = 8;

/// Ids of the counts of an RTK block and the number of values of each: R01 the epochs,
/// R02 and R03 the satellite records per system, R04 to R11 the results of the runs.
pub const RTK_SET_COUNTS: [(&str, usize); 11] = [
    ("R01", 3),
    ("R02", RECORD_SYSTEMS),
    ("R03", RECORD_SYSTEMS),
    ("R04", RTK_RUN_COUNT_VALUES),
    ("R05", RTK_RUN_COUNT_VALUES),
    ("R06", RTK_RUN_COUNT_VALUES),
    ("R07", RTK_RUN_COUNT_VALUES),
    ("R08", RTK_RUN_COUNT_VALUES),
    ("R09", RTK_RUN_COUNT_VALUES),
    ("R10", RTK_RUN_COUNT_VALUES),
    ("R11", RTK_RUN_COUNT_VALUES),
];

/// The solution lines of a run by its count: every value but the last one.
pub fn rtk_run_lines(values: &[u64]) -> u64 {
    values
        .split_last()
        .map_or(0, |(_, lines)| lines.iter().sum())
}

/// The number of systems in a count of the record that is given per system.
pub const RECORD_SYSTEMS: usize = 7;

/// The order of the systems in the counts of the record file: G R E S J C I (section 10
/// of `testdata/reference/commands.txt`, "Local record file").
pub const RECORD_SYSTEM_ORDER: [System; RECORD_SYSTEMS] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Sbas,
    System::Qzss,
    System::BeiDou,
    System::Navic,
];

/// Start of the name of a data set block; one or more ASCII digits follow.
pub const SET_PREFIX: &str = "local_set_";

/// End of the name of the second block of a data set.
pub const B_SUFFIX: &str = "_b";

/// The name of the second block of the data set `set`.
pub fn b_block_name(set: &str) -> String {
    format!("{set}{B_SUFFIX}")
}

/// The folder name that every path of the record starts with.
pub const LOCAL_FOLDER_PREFIX: &str = "testdata-local/";

/// The first and last byte of the printable ASCII range (rule P1).
const PRINTABLE_FIRST: u8 = 0x20;
const PRINTABLE_LAST: u8 = 0x7E;
/// Length of a SHA-256 value in lower case hex digits (rule P7).
const SHA256_HEX_LEN: usize = 64;

/// The values of the wanted block of the record file. It has no `Debug` on purpose.
pub struct LocalRecord {
    files: Vec<(String, u64)>,
    counts: Vec<(String, Vec<u64>)>,
}

/// An error text: the rule id, the line number, a short fixed reason.
fn fail(rule: &str, line: usize, reason: &str) -> String {
    format!("{rule} line {line}: {reason}")
}

/// A whole number of 1 or more digits that fits `u64` (rules P7 and P9).
fn parse_u64(field: &str) -> Option<u64> {
    if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    field.parse::<u64>().ok()
}

/// A SHA-256 value: 64 characters of `0-9a-f` (rule P7).
fn is_sha256_hex(field: &str) -> bool {
    field.len() == SHA256_HEX_LEN
        && field
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Rule P1: bytes, final LF, no empty line. Returns the lines without their LF.
fn split_lines(text: &str) -> Result<Vec<&str>, String> {
    let mut line = 1;
    for byte in text.bytes() {
        if byte == b'\n' {
            line += 1;
        } else if !(PRINTABLE_FIRST..=PRINTABLE_LAST).contains(&byte) {
            return Err(fail("P1", line, "byte outside 0x20 to 0x7E and LF"));
        }
    }
    if !text.ends_with('\n') {
        return Err(fail("P1", line, "the text does not end with LF"));
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The text ends with LF, so the last piece is empty and is no line.
    lines.pop();
    for (index, piece) in lines.iter().enumerate() {
        if piece.is_empty() {
            return Err(fail("P1", index + 1, "empty line"));
        }
    }
    Ok(lines)
}

/// The values of one block while it is read.
struct Block {
    wanted: bool,
    files: Vec<(String, u64)>,
    counts: Vec<(String, Vec<u64>)>,
    last_path: Option<String>,
}

/// Parses the record text and returns the block of the set `set`. `counts` is the
/// table of the ids with the number of values of each; it applies to the wanted block
/// only (rule P11). The error text starts with the rule id (P1, P2 or P4 to P11).
pub fn parse_local_record(
    text: &str,
    set: &str,
    counts: &[(&str, usize)],
) -> Result<LocalRecord, String> {
    let lines = split_lines(text)?;
    let mut names: Vec<&str> = Vec::new();
    let mut block: Option<Block> = None;
    let mut found: Option<LocalRecord> = None;

    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        // A comment line is skipped.
        if line.starts_with('#') {
            continue;
        }
        // P2: one blank between fields, none at the start or the end.
        if line.starts_with(' ') || line.ends_with(' ') || line.contains("  ") {
            return Err(fail(
                "P2",
                number,
                "blank at the start or the end, or two blanks",
            ));
        }
        let fields: Vec<&str> = line.split(' ').collect();
        match fields[0] {
            "set" => {
                if block.is_some() {
                    return Err(fail("P5", number, "set inside a block"));
                }
                if fields.len() != 2 {
                    return Err(fail("P5", number, "set needs 2 fields"));
                }
                if names.contains(&fields[1]) {
                    return Err(fail("P6", number, "set name used twice"));
                }
                names.push(fields[1]);
                block = Some(Block {
                    wanted: fields[1] == set,
                    files: Vec::new(),
                    counts: Vec::new(),
                    last_path: None,
                });
            }
            "end" => {
                if fields.len() != 1 {
                    return Err(fail("P5", number, "end needs 1 field"));
                }
                let Some(done) = block.take() else {
                    return Err(fail("P5", number, "end outside a block"));
                };
                if done.wanted {
                    for (id, _) in counts {
                        if !done.counts.iter().any(|(have, _)| have == id) {
                            return Err(format!("P11 line {number}: id {id} is missing"));
                        }
                    }
                    found = Some(LocalRecord {
                        files: done.files,
                        counts: done.counts,
                    });
                }
            }
            "file" => {
                let Some(open) = block.as_mut() else {
                    return Err(fail("P5", number, "file outside a block"));
                };
                if fields.len() != 4 {
                    return Err(fail("P7", number, "file needs 4 fields"));
                }
                let Some(size) = parse_u64(fields[2]) else {
                    return Err(fail(
                        "P7",
                        number,
                        "size is not a whole number that fits u64",
                    ));
                };
                if !is_sha256_hex(fields[3]) {
                    return Err(fail("P7", number, "hash is not 64 lower case hex digits"));
                }
                if let Some(last) = &open.last_path
                    && fields[1].as_bytes() <= last.as_bytes()
                {
                    return Err(fail("P8", number, "paths are not strictly rising"));
                }
                open.last_path = Some(fields[1].to_string());
                if open.wanted {
                    open.files.push((fields[1].to_string(), size));
                }
            }
            "count" => {
                let Some(open) = block.as_mut() else {
                    return Err(fail("P5", number, "count outside a block"));
                };
                if fields.len() < 3 {
                    return Err(fail("P9", number, "count needs 3 or more fields"));
                }
                let mut values = Vec::with_capacity(fields.len() - 2);
                for field in &fields[2..] {
                    let Some(value) = parse_u64(field) else {
                        return Err(fail(
                            "P9",
                            number,
                            "value is not a whole number that fits u64",
                        ));
                    };
                    values.push(value);
                }
                if open.wanted {
                    let Some((_, want)) = counts.iter().find(|(id, _)| *id == fields[1]) else {
                        return Err(fail("P11", number, "id is not in the table"));
                    };
                    if open.counts.iter().any(|(have, _)| have == fields[1]) {
                        return Err(fail("P11", number, "id twice"));
                    }
                    if values.len() != *want {
                        return Err(fail("P11", number, "wrong number of values"));
                    }
                    open.counts.push((fields[1].to_string(), values));
                }
            }
            _ => return Err(fail("P4", number, "unknown first field")),
        }
    }
    if block.is_some() {
        return Err(fail(
            "P5",
            lines.len(),
            "the text ends inside a block (no end)",
        ));
    }
    found.ok_or_else(|| "P10 the text has no block of the wanted set".to_string())
}

/// Builds a path in the folder `reference/` of the local folder, from the set name and
/// the ending of the file name (the variables `F`, `P3`, `P4`, `P5`, `P7` and `P8` of the
/// record script in `testdata-local/reference/data-sets.txt`).
fn reference_relative(set: &str, ending: &str) -> String {
    format!("reference/{set}{ending}")
}

/// The UBX log of the set, relative to the local folder (`testdata-local/ubx/<name>.ubx`,
/// the input of the runs of the local data set). The one place where this name is
/// written.
pub fn ubx_log_relative(set: &str) -> String {
    format!("ubx/{set}.ubx")
}

/// The GLONASS navigation file of run 1 (`-g`), relative to the local folder.
pub fn rinex2_gnav_relative(set: &str) -> String {
    reference_relative(set, ".gnav")
}

/// The 2.11 GPS navigation file of run 1 (`-n`), relative to the local folder.
pub fn rinex2_nav_relative(set: &str) -> String {
    reference_relative(set, ".nav")
}

/// The 2.11 observation file of run 1 (`-o`), relative to the local folder.
pub fn rinex2_obs_relative(set: &str) -> String {
    reference_relative(set, ".obs")
}

/// The 3.04 navigation file of run 2, relative to the local folder.
pub fn rinex3_nav_relative(set: &str) -> String {
    reference_relative(set, "_304.nav")
}

/// The 3.04 observation file of run 2, relative to the local folder.
pub fn rinex3_obs_relative(set: &str) -> String {
    reference_relative(set, "_304.obs")
}

/// The 3.04 observation file of run 9 (combined codes), relative to the local folder.
pub fn rinex3_obs_combined_relative(set: &str) -> String {
    reference_relative(set, "_304c.obs")
}

/// The 3.04 navigation file of run 9 (combined codes), relative to the local folder.
pub fn rinex3_nav_combined_relative(set: &str) -> String {
    reference_relative(set, "_304c.nav")
}

/// The 3.04 navigation file of run 11 (without SBAS), relative to the local folder.
pub fn rinex3_nav_no_sbas_relative(set: &str) -> String {
    reference_relative(set, "_304s.nav")
}

/// The 3.04 observation file of run 11 (without SBAS), relative to the local folder.
pub fn rinex3_obs_no_sbas_relative(set: &str) -> String {
    reference_relative(set, "_304s.obs")
}

/// The 3.04 observation file of run 12 (run 2 with `-sortsats`), relative to the local
/// folder.
pub fn rinex3_obs_sorted_relative(set: &str) -> String {
    reference_relative(set, "_304o.obs")
}

/// The 3.04 observation file of run 13 (run 2 with `-halfc`), relative to the local
/// folder.
pub fn rinex3_obs_half_cycle_relative(set: &str) -> String {
    reference_relative(set, "_304hc.obs")
}

/// The 3.05 navigation file of run 6, relative to the local folder.
pub fn rinex305_nav_relative(set: &str) -> String {
    reference_relative(set, "_305.nav")
}

/// The solution file of run 7 (`-sys G,R,E` with the 3.05 navigation file, the variable
/// `P7`), relative to the local folder.
pub fn spp_gre_305nav_pos_relative(set: &str) -> String {
    reference_relative(set, "_305nav_spp_gre.pos")
}

/// The solution file of run 8 (`-sys G,R,E,J,C` with the 3.05 navigation file, the
/// variable `P8`), relative to the local folder.
pub fn spp_all_305nav_pos_relative(set: &str) -> String {
    reference_relative(set, "_305nav_spp_all.pos")
}

/// The solution file of run 5 (`-sys G,R,E,J,C`, the variable `P5`), relative to the
/// local folder.
pub fn spp_all_pos_relative(set: &str) -> String {
    reference_relative(set, "_304_spp_all.pos")
}

/// The solution file of run 4 (`-sys G,R,E`, the variable `P4`), relative to the local
/// folder.
pub fn spp_gre_pos_relative(set: &str) -> String {
    reference_relative(set, "_304_spp_gre.pos")
}

/// The solution file of run 3 (`-sys G`, the variable `P3`), relative to the local
/// folder.
pub fn spp_gps_pos_relative(set: &str) -> String {
    reference_relative(set, "_spp_gps.pos")
}

/// The UBX log of the rover of an RTK set; `number` is the position of its block among
/// the RTK blocks of the record, from 1.
pub fn rtk_ubx_relative(number: usize) -> String {
    format!("ubx/rtk_pair_{number}.ubx")
}

/// The RTCM 3 log of the base of an RTK set, `number` as in [`rtk_ubx_relative`].
pub fn rtk_rtcm_relative(number: usize) -> String {
    format!("rtcm/rtk_pair_{number}.rtcm3")
}

/// A file of the folder `reference/` of the RTK block `block`: the block name without
/// [`RTK_SUFFIX`], `_` and `ending`.
pub fn rtk_reference_relative(block: &str, ending: &str) -> String {
    let set = block.strip_suffix(RTK_SUFFIX).unwrap_or(block);
    format!("reference/{set}_{ending}")
}

/// The files of a local data set, as the record script in
/// `testdata-local/reference/data-sets.txt` writes them: 12 paths from the repository
/// root, in byte order (the order the record keeps, rule P8). The names come from the
/// helpers above, which are the one owner of the names.
pub fn data_set_files(set: &str) -> Vec<String> {
    [
        rinex2_gnav_relative(set),
        rinex2_nav_relative(set),
        rinex2_obs_relative(set),
        rinex3_nav_relative(set),
        rinex3_obs_relative(set),
        spp_all_pos_relative(set),
        spp_gre_pos_relative(set),
        rinex305_nav_relative(set),
        spp_all_305nav_pos_relative(set),
        spp_gre_305nav_pos_relative(set),
        spp_gps_pos_relative(set),
        ubx_log_relative(set),
    ]
    .iter()
    .map(|relative| format!("{LOCAL_FOLDER_PREFIX}{relative}"))
    .collect()
}

/// The path of a file in the local folder. Panics when the file does not exist. The
/// text is fixed and holds no path, and `#[track_caller]` gives the location of the
/// caller, so a failing local test names the call that opened the file.
#[track_caller]
pub fn local_file(folder: &Path, relative: &str) -> PathBuf {
    let path = folder.join(relative);
    assert!(path.is_file(), "the local test data file does not exist");
    path
}

/// Panics with the path, the set and the error text. Each caller line is its own
/// location, so the location that the hook of a local test prints names the rule.
#[track_caller]
fn rule_panic(path: &Path, set: &str, error: &str) -> ! {
    panic!("record {} set {set}: {error}", path.display())
}

/// Reads and parses the record file. Panics with a text that names the path, the set
/// and the error text. Each rule id (P1, P2 or P4 to P11) panics on a line of its own
/// below, and a read error and a byte error have lines of their own, so the location
/// of the panic names the cause.
pub fn read_local_record(path: &Path, set: &str, counts: &[(&str, usize)]) -> LocalRecord {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|error| panic!("cannot read the record {}: {error}", path.display()));
    let text = String::from_utf8(bytes).unwrap_or_else(|_| {
        panic!(
            "record {} set {set}: P1 the bytes are not ASCII",
            path.display()
        )
    });
    match parse_local_record(&text, set, counts) {
        Ok(record) => record,
        // The rule id is the first word of the error text.
        Err(error) => match error.split(' ').next().unwrap_or_default() {
            "P1" => rule_panic(path, set, &error),
            "P2" => rule_panic(path, set, &error),
            "P4" => rule_panic(path, set, &error),
            "P5" => rule_panic(path, set, &error),
            "P6" => rule_panic(path, set, &error),
            "P7" => rule_panic(path, set, &error),
            "P8" => rule_panic(path, set, &error),
            "P9" => rule_panic(path, set, &error),
            "P10" => rule_panic(path, set, &error),
            "P11" => rule_panic(path, set, &error),
            _ => rule_panic(path, set, &error),
        },
    }
}

impl LocalRecord {
    /// The values of the count `id`. Panics, and names the id, when it is missing.
    pub fn count(&self, id: &str) -> &[u64] {
        match self.counts.iter().find(|(have, _)| have == id) {
            Some((_, values)) => values,
            None => panic!("the record has no count {id}"),
        }
    }

    /// The size of the file `path` (as written in the record). Panics, and names the
    /// path, when it is missing.
    pub fn file_size(&self, path: &str) -> u64 {
        match self.files.iter().find(|(have, _)| have == path) {
            Some((_, size)) => *size,
            None => panic!("the record has no file {path}"),
        }
    }

    /// The path and the size of each file, in record order.
    pub fn files(&self) -> impl Iterator<Item = (&str, u64)> {
        self.files.iter().map(|(path, size)| (path.as_str(), *size))
    }
}

/// Sets a panic hook that writes only the location of the panic, and the check and the
/// set when the runner works on one. So no text of an `assert!` and no value of a panic
/// of a slice or of a parser reaches the output.
///
/// This is one of the two prints of this module (the other is the status lines of
/// `run_each_set`). Every local test calls it first (`run_sets` does).
pub fn quiet_panics() {
    std::panic::set_hook(Box::new(|info| {
        let (file, line) = info
            .location()
            .map_or(("unknown", 0), |at| (at.file(), at.line()));
        let running = RUNNING
            .try_with(|running| running.try_borrow().ok().and_then(|held| held.clone()))
            .ok()
            .flatten();
        match running {
            Some((check, set)) => {
                eprintln!("local test failed at {file}:{line} check {check} set {set}")
            }
            None => eprintln!("local test failed at {file}:{line}"),
        }
    }));
}

/// Is `name` the name of a data set block: `SET_PREFIX` and one or more ASCII digits.
fn is_numbered_set(name: &str) -> bool {
    name.strip_prefix(SET_PREFIX)
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// The names of the `set` lines that `is_numbered_set` takes, in file order. Rule P1
/// holds for the text; the other rules are checked when a block is read.
pub fn set_names(text: &str) -> Result<Vec<String>, String> {
    let lines = split_lines(text)?;
    Ok(lines
        .iter()
        .filter_map(|line| line.strip_prefix("set "))
        .filter(|name| is_numbered_set(name))
        .map(str::to_string)
        .collect())
}

/// The names of the RTK blocks of the record (`local_set_`, digits and [`RTK_SUFFIX`]),
/// in file order.
pub fn rtk_block_names(text: &str) -> Result<Vec<String>, String> {
    let lines = split_lines(text)?;
    Ok(lines
        .iter()
        .filter_map(|line| line.strip_prefix("set "))
        .filter(|name| name.strip_suffix(RTK_SUFFIX).is_some_and(is_numbered_set))
        .map(str::to_string)
        .collect())
}

/// One data set as a check sees it. It has no `Debug`.
pub struct LocalSet {
    folder: PathBuf,
    name: String,
    number: usize,
}

impl LocalSet {
    /// The name of the data set.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The position of the set among the sets of its kind, from 1.
    pub fn number(&self) -> usize {
        self.number
    }

    /// The local test data folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The path of a file in the local folder; panics when it does not exist.
    #[track_caller]
    pub fn file(&self, relative: &str) -> PathBuf {
        local_file(&self.folder, relative)
    }

    /// The main block of the record for this set.
    #[track_caller]
    pub fn record(&self) -> LocalRecord {
        read_local_record(&self.file(LOCAL_RECORD), &self.name, &DATA_SET_COUNTS)
    }

    /// The block of the record of an RTK set.
    #[track_caller]
    pub fn record_rtk(&self) -> LocalRecord {
        read_local_record(&self.file(LOCAL_RECORD), &self.name, &RTK_SET_COUNTS)
    }

    /// The second block of the record for this set.
    #[track_caller]
    pub fn record_b(&self) -> LocalRecord {
        let name = b_block_name(&self.name);
        read_local_record(&self.file(LOCAL_RECORD), &name, &DATA_SET_B_COUNTS)
    }
}

/// A check stopped because a premise does not hold on the set. It has no `Debug`.
pub struct Skip {
    at: &'static Location<'static>,
    why: &'static str,
}

impl Skip {
    /// The source file of the premise.
    pub fn file(&self) -> &'static str {
        self.at.file()
    }

    /// The source line of the premise.
    pub fn line(&self) -> u32 {
        self.at.line()
    }

    /// The fixed text of the premise.
    pub fn why(&self) -> &'static str {
        self.why
    }
}

/// The result of a check on one set: `Err` is a skip, a failure is a panic.
pub type Checked = Result<(), Skip>;

/// Stops the check on this set with a skip when `holds` is false. Use it only for a set
/// that has nothing to compare or that reaches a named known difference.
#[track_caller]
pub fn premise(holds: bool, why: &'static str) -> Checked {
    if holds {
        Ok(())
    } else {
        Err(Skip {
            at: Location::caller(),
            why,
        })
    }
}

thread_local! {
    /// The check and the set that the runner works on, for the panic hook.
    static RUNNING: RefCell<Option<(&'static str, String)>> = const { RefCell::new(None) };
}

/// How many sets passed, were skipped and failed.
pub struct SetsOutcome {
    pub passed: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// Runs `check` on every data set of the record, in file order. A failed set does not
/// stop the next. It prints one status line per set.
pub fn run_each_set<F: Fn(&LocalSet) -> Checked>(folder: &Path, check: F) -> SetsOutcome {
    run_each_named(folder, set_names, check)
}

/// [`run_each_set`] for the RTK sets of the record.
pub fn run_each_rtk_set<F: Fn(&LocalSet) -> Checked>(folder: &Path, check: F) -> SetsOutcome {
    run_each_named(folder, rtk_block_names, check)
}

/// The one runner: `check` on each set that `names_of` finds in the record text.
fn run_each_named<F: Fn(&LocalSet) -> Checked>(
    folder: &Path,
    names_of: fn(&str) -> Result<Vec<String>, String>,
    check: F,
) -> SetsOutcome {
    let check_name = std::any::type_name::<F>();
    let bytes = std::fs::read(local_file(folder, LOCAL_RECORD))
        .unwrap_or_else(|_| panic!("cannot read the local record"));
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|_| panic!("P1 the bytes of the local record are not ASCII"));
    let names = names_of(&text).unwrap_or_else(|error| panic!("{error}"));
    let mut outcome = SetsOutcome {
        passed: 0,
        skipped: 0,
        failed: 0,
    };
    for (index, name) in names.into_iter().enumerate() {
        RUNNING.with(|running| *running.borrow_mut() = Some((check_name, name.clone())));
        let set = LocalSet {
            folder: folder.to_path_buf(),
            name,
            number: index + 1,
        };
        let result = catch_unwind(AssertUnwindSafe(|| check(&set)));
        RUNNING.with(|running| *running.borrow_mut() = None);
        let name = set.name();
        match result {
            Ok(Ok(())) => {
                outcome.passed += 1;
                println!("local check {check_name} set {name}: passed");
            }
            Ok(Err(skip)) => {
                outcome.skipped += 1;
                println!(
                    "local check {check_name} set {name}: skipped at {}:{}: {}",
                    skip.file(),
                    skip.line(),
                    skip.why()
                );
            }
            Err(_) => {
                outcome.failed += 1;
                println!("local check {check_name} set {name}: failed");
            }
        }
    }
    outcome
}

/// Fails when a set failed or when no set ran the check to its end.
pub fn assert_outcome(outcome: &SetsOutcome) {
    assert!(outcome.failed == 0, "a data set failed the check");
    assert!(outcome.passed > 0, "no data set ran the check to its end");
}

/// The body of a local test: quiet panics, the check on every set, then the verdict.
pub fn run_sets<F: Fn(&LocalSet) -> Checked>(folder: &Path, check: F) {
    quiet_panics();
    let outcome = run_each_set(folder, check);
    assert_outcome(&outcome);
}

/// [`run_sets`] for the RTK sets of the record.
pub fn run_rtk_sets<F: Fn(&LocalSet) -> Checked>(folder: &Path, check: F) {
    quiet_panics();
    let outcome = run_each_rtk_set(folder, check);
    assert_outcome(&outcome);
}
