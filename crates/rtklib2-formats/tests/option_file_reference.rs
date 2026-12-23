//! The reader and the writer of option files on the stored option files.
//!
//! `testdata/options/unusual.conf` holds lines that RTKLIB-EX reads in a doubtful way;
//! its texts of RTKLIB-EX name the lines 7, 11 and 14. `testdata/options/opts1.conf`
//! and `testdata/options/rtknavi_example.conf` are files of the RTKLIB-EX repository.
//! `testdata/options/lists_written.conf` is the file that holds the values of
//! `testdata/options/lists.conf` in their written form; its values and texts do not
//! come from the code under test. The key lines of `testdata/options/f9p_ppk.conf` and
//! `testdata/options/rtknavi_example.conf` are text of RTKLIB programs. Each assert
//! message names the stored file.

mod common;

use common::{read_bytes, testdata};
use rtklib2_formats::options::{OptionNoteKind as Kind, OptionSet, read_options_file};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The names of the stored option files, below `testdata/`.
fn stored_files() -> Vec<String> {
    let mut names = Vec::new();
    for folder in ["options", "reference"] {
        for entry in std::fs::read_dir(testdata(folder)).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".conf") {
                names.push(format!("{folder}/{name}"));
            }
        }
    }
    names.sort();
    names
}

fn written(set: &OptionSet) -> String {
    let mut file = Vec::new();
    set.write(&mut file, "rtklib2 options").unwrap();
    String::from_utf8(file).unwrap()
}

/// Read, write and read: an equal set and no note. The written files stay in a folder
/// of the build, so that RTKLIB-EX can read them (section of `commands.txt` on option
/// files).
#[test]
fn each_stored_file_is_read_back_from_its_written_form() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("written-options");
    std::fs::create_dir_all(&folder).unwrap();
    println!("written option files: {}", folder.display());
    let names = stored_files();
    assert!(names.len() >= 105, "{} stored option files", names.len());
    let mut used = BTreeSet::new();
    for name in names {
        let (set, _) = read_options_file(testdata(&name)).unwrap();
        let file = name.rsplit('/').next().unwrap();
        assert!(used.insert(file.to_owned()), "{name}: name used twice");
        let path = folder.join(file);
        std::fs::write(&path, written(&set)).unwrap();
        let (read, notes) = read_options_file(&path).unwrap();
        assert_eq!(notes, [], "{name}");
        assert_eq!(read, set, "{name}");
    }
}

#[test]
fn hand_written_lists_are_written_as_the_written_file() {
    let (set, _) = read_options_file(testdata("options/lists.conf")).unwrap();
    let expected = String::from_utf8(read_bytes("options/lists_written.conf")).unwrap();
    assert_eq!(written(&set), expected, "lists.conf");
}

/// The key lines of a file that differ from the lines of the written form of its set,
/// as pairs of the text of the file and the written text; and the count of key lines.
fn other_lines(name: &str) -> (usize, Vec<(String, String)>) {
    let (set, _) = read_options_file(testdata(name)).unwrap();
    let ours = written(&set);
    let text = String::from_utf8(read_bytes(name)).unwrap();
    let key = |line: &str| line.split('=').next().unwrap().trim_end().to_owned();
    let mut count = 0;
    let mut other = Vec::new();
    for line in text.lines() {
        if line.starts_with('#') || !line.contains('=') {
            continue;
        }
        count += 1;
        let written = ours.lines().find(|ours| key(ours) == key(line)).unwrap();
        if written != line {
            other.push((line.to_owned(), written.to_owned()));
        }
    }
    (count, other)
}

/// The other lines have the comment text of an older version of RTKLIB.
#[test]
fn files_of_rtklib_programs_keep_their_key_lines() {
    let pair = |file: &str, ours: &str| (file.to_owned(), ours.to_owned());
    let tides = pair(
        "pos1-tidecorr      =off        # (0:off,1:on,2:otl)",
        "pos1-tidecorr      =0          # (1:solid+2:otl+4:spole)",
    );
    let limit = |number: &str| {
        let line = format!("pos2-rejionno      ={number}          # (m");
        pair(&format!("{line})"), &format!("{line} (DEPRECATED))"))
    };
    let expected = (125, vec![tides, limit("2")]);
    assert_eq!(
        other_lines("options/f9p_ppk.conf"),
        expected,
        "f9p_ppk.conf"
    );
    let expected = (125, vec![limit("1")]);
    let name = "options/rtknavi_example.conf";
    assert_eq!(other_lines(name), expected, "rtknavi_example.conf");
}

fn notes(name: &str) -> Vec<(usize, Kind)> {
    let (_, notes) = read_options_file(testdata(name)).unwrap();
    notes
        .into_iter()
        .map(|note| (note.line, note.kind))
        .collect()
}

fn read_as(key: &'static str, written: &str, used: &str) -> Kind {
    Kind::ValueReadAs {
        key,
        written: written.into(),
        used: used.into(),
    }
}

fn part(name: &str, key: &'static str) -> Kind {
    Kind::PartOfKey {
        name: name.into(),
        key,
    }
}

fn not_used(key: &'static str, value: &str) -> Kind {
    Kind::ValueNotUsed {
        key,
        value: value.into(),
    }
}

#[test]
fn unusual_file_gives_its_notes() {
    let expected = [
        (4, part("frequency", "pos1-frequency")),
        (6, Kind::Repeated { key: "pos1-elmask" }),
        (6, read_as("pos1-elmask", "17.5deg", "17.5")),
        (7, not_used("pos1-dynamics", " off")),
        (8, read_as("pos1-ionoopt", "brd", "brdc")),
        (10, read_as("pos1-soltype", "", "forward")),
        (11, Kind::NoEqualSign),
        (
            12,
            Kind::UnknownKey {
                name: "pos9-unknown".into(),
            },
        ),
        (
            13,
            Kind::UnknownKey {
                name: "  pos1-navsys".into(),
            },
        ),
        (14, not_used("pos2-armode", "hold")),
        (15, Kind::Repeated { key: "pos2-armode" }),
        (18, read_as("out-timeform", "h", "hms")),
    ];
    assert_eq!(notes("options/unusual.conf"), expected, "unusual.conf");
}

#[test]
fn stored_files_of_runs_give_no_note() {
    let mut names: Vec<String> = std::fs::read_dir(testdata("reference"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".conf"))
        .map(|name| format!("reference/{name}"))
        .collect();
    assert!(names.len() >= 99, "{} stored option files", names.len());
    names.extend([
        "options/f9p_ppk.conf".into(),
        "options/rtknavi_example.conf".into(),
    ]);
    for name in names {
        assert_eq!(notes(&name), [], "{name}");
    }
}

#[test]
fn old_file_gives_two_notes() {
    let expected = [
        (8, part("pos1-snrmask", "pos1-snrmask_r")),
        (
            44,
            Kind::UnknownKey {
                name: "stats-errratio".into(),
            },
        ),
    ];
    assert_eq!(notes("options/opts1.conf"), expected, "opts1.conf");
}

#[test]
fn hand_written_lists_give_the_values_of_the_written_file() {
    let expected = [
        (3, part("exclsat", "pos1-exclsats")),
        (
            3,
            read_as(
                "pos1-exclsats",
                "G11,G12 +E14 5 194 g13 C99 R14x E21 +E21 +E23 E23",
                "G05 G11 R14 +E14 +E21 E23 J02",
            ),
        ),
        (
            5,
            read_as(
                "pos1-snrmask_L1",
                ",, 38.5,40.25 , 41,x,43",
                "38.5,40.25,41,0,43,0,0,0,0",
            ),
        ),
        (7, read_as("pos1-navsys", "61+2", "61")),
        (8, read_as("stats-snrmax", "+46.5dB", "46.5")),
        (12, read_as("out-timesys", "u", "utc")),
    ];
    assert_eq!(notes("options/lists.conf"), expected, "lists.conf");
    let (lists, _) = read_options_file(testdata("options/lists.conf")).unwrap();
    let (written, notes) = read_options_file(testdata("options/lists_written.conf")).unwrap();
    assert_eq!(notes, [], "lists_written.conf");
    for ((key, value), (_, other)) in lists.iter().zip(written.iter()) {
        assert_eq!(value, other, "lists.conf: {key}");
    }
    assert_eq!(lists, written, "lists.conf");
}
