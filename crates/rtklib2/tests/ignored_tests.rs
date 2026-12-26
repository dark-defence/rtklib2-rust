//! Registry of ignored tests. Every ignored test of the workspace belongs to one kind of
//! the table `KINDS`. A kind names the exact reason text of the ignore attribute, the
//! start of the test name, the places where such tests may live, the environment variable
//! that the test reads, what it needs and how to run it. The shared name start `local_`
//! has one owner, `common::LOCAL_TEST_NAME`.
//!
//! The test reads the sources like `public_text` does: a walk by `std::fs`, no `git` call
//! and no child process. It reads every `.rs` file that `common::walk` finds below
//! `crates`, in sorted order, and leaves this file out. A line whose trimmed text
//! starts with `#[ignore` is an ignore attribute. Later lines whose trimmed text starts
//! with `#[` or `//` are skipped; the next line must start with `fn ` after trimming, and
//! it gives the test name. Each hit prints as `path:line: tag text`. The rules:
//!
//! * I1: the attribute has the form `#[ignore = "<text>"]`; a bare attribute is a hit,
//!   and so is an ignore inside `cfg_attr` (the word `ignore` in an attribute that
//!   starts with `#[cfg_attr(`, also over several lines).
//! * I2: `<text>` is the reason of a kind.
//! * I3: the test name starts with the name start of that kind.
//! * I4: the path lies in a place of that kind (a folder prefix or the exact file).
//! * I5: every kind is used by at least one test.
//! * I6: the variable of a kind stands as a string literal (`"NAME"`) in at least one
//!   `.rs` file in its places; the bare name in a comment is not enough.

use std::fs;
use std::path::Path;

mod common;

use common::{
    ATTRIBUTE_START, COMMENT_START, CRATES_DIR, IGNORE_START, LOCAL_TEST_NAME, is_rust_source,
    root, walk,
};

/// This file. Its table and its unit tests hold ignore attributes as text, so it is not
/// read.
const THIS_FILE: &str = "crates/rtklib2/tests/ignored_tests.rs";

/// Start of an ignore attribute that has a reason.
const IGNORE_WITH_REASON: &str = "#[ignore = \"";

/// End of an ignore attribute that has a reason.
const IGNORE_END: &str = "\"]";

/// Start of an attribute that applies other attributes under a condition.
const CFG_ATTR_START: &str = "#[cfg_attr(";

/// The word that marks an ignore inside such an attribute.
const IGNORE_WORD: &str = "ignore";

/// End of an attribute, as the end of a trimmed line.
const ATTRIBUTE_END: &str = "]";

/// Start of a test function, as a trimmed line.
const FN_START: &str = "fn ";

/// One kind of ignored test.
struct Kind {
    /// The exact reason text of the ignore attribute.
    reason: &'static str,
    /// The test name starts with this text.
    name_start: &'static str,
    /// Where such tests may live: a folder (ends with `/`) or one file.
    places: &'static [&'static str],
    /// The environment variable that the test reads.
    variable: &'static str,
    /// What the test needs.
    needs: &'static str,
    /// How to run it.
    run: &'static str,
}

/// The kinds of ignored tests.
const KINDS: [Kind; 4] = [
    Kind {
        reason: "local data",
        name_start: LOCAL_TEST_NAME,
        places: &[
            "crates/rtklib2-formats/tests/",
            "crates/rtklib2-stream/tests/",
            "crates/rtklib2-gui/src/",
        ],
        variable: "RTKLIB2_LOCAL_TESTDATA",
        needs: "receiver logs and C output in a local folder that is not in Git, named by \
                the variable",
        run: "RTKLIB2_LOCAL_TESTDATA=<folder> cargo test -p <crate> -- --ignored local_",
    },
    Kind {
        reason: "needs a receiver on a serial port",
        name_start: "receiver_",
        places: &["crates/rtklib2-stream/tests/receiver.rs"],
        variable: "RTKLIB2_RECEIVER_PORT",
        needs: "a u-blox receiver on the serial port that the variable names",
        run: "RTKLIB2_RECEIVER_PORT=<port> cargo test -p rtklib2-stream --test receiver -- \
              --ignored",
    },
    Kind {
        reason: "draws pictures for the guide",
        name_start: "picture_",
        places: &["crates/rtklib2-gui/src/app/guide_images.rs"],
        variable: "RTKLIB2_GUIDE_IMAGES",
        needs: "a graphics adapter and an output folder that the variable names",
        run: "RTKLIB2_GUIDE_IMAGES=<folder> cargo test -p rtklib2-gui -- --ignored picture_",
    },
    Kind {
        reason: "makes the built-in world map",
        name_start: "world_map_",
        places: &["crates/rtklib2-gui/src/map/world_build.rs"],
        variable: "RTKLIB2_WORLD_SOURCES",
        needs: "five files of Natural Earth v5.1.2 in the folder that the variable names",
        run: "RTKLIB2_WORLD_SOURCES=<folder> cargo test -p rtklib2-gui -- --ignored world_map_",
    },
];

/// One finding: path, line number (from 1; 0 when no line applies), rule tag and text.
#[derive(Debug, PartialEq)]
struct Hit {
    path: String,
    line: usize,
    tag: &'static str,
    text: String,
}

impl Hit {
    fn new(path: &str, line: usize, tag: &'static str, text: &str) -> Hit {
        Hit {
            path: path.to_string(),
            line,
            tag,
            text: text.to_string(),
        }
    }
}

/// The sorted sources below `crates` as pairs of path and text, this file left out.
fn read_sources(root: &Path) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    walk(root, CRATES_DIR, is_rust_source, &mut paths);
    paths.retain(|p| p != THIS_FILE);
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let text = fs::read_to_string(root.join(&p))
                .unwrap_or_else(|e| panic!("cannot read {p}: {e}"));
            (p, text)
        })
        .collect()
}

/// The reason text of an attribute of the form `#[ignore = "<text>"]`, or `None`.
fn reason_of(attribute: &str) -> Option<&str> {
    let inner = attribute
        .strip_prefix(IGNORE_WITH_REASON)?
        .strip_suffix(IGNORE_END)?;
    (!inner.contains('"')).then_some(inner)
}

/// The name of the test after line `index` (0-based). Later lines whose trimmed text
/// starts with `#[` or `//` are skipped; the next line must start with `fn ` after
/// trimming. The name is cut at the first `(` or `<`; another line or none gives `None`.
fn test_name<'a>(lines: &[&'a str], index: usize) -> Option<&'a str> {
    let line = lines[index + 1..]
        .iter()
        .copied()
        .map(str::trim)
        .find(|t| !t.starts_with(ATTRIBUTE_START) && !t.starts_with(COMMENT_START))?;
    let rest = line.strip_prefix(FN_START)?;
    let end = rest.find(['(', '<']).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// The text of the attribute that starts at line `index` (0-based): its trimmed lines
/// up to the first one that ends with `]`, joined by a space.
fn attribute_text(lines: &[&str], index: usize) -> String {
    let mut parts = Vec::new();
    for line in &lines[index..] {
        let t = line.trim();
        parts.push(t);
        if t.ends_with(ATTRIBUTE_END) {
            break;
        }
    }
    parts.join(" ")
}

/// True when `text` holds the word `ignore` (letters, digits and `_` make a word).
fn has_ignore_word(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| word == IGNORE_WORD)
}

/// True when `path` lies in `place`: a folder prefix (ends with `/`) or the exact file.
fn in_place(path: &str, place: &str) -> bool {
    if place.ends_with('/') {
        path.starts_with(place)
    } else {
        path == place
    }
}

/// Applies the rules I1 to I6 to the sources. Returns the hits and, for each kind, the
/// number of tests that use it.
fn check(sources: &[(String, String)], kinds: &[Kind]) -> (Vec<Hit>, Vec<usize>) {
    let mut hits = Vec::new();
    let mut counts = vec![0; kinds.len()];
    for (path, text) in sources {
        let lines: Vec<&str> = text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let attribute = line.trim();
            let number = index + 1;
            if attribute.starts_with(CFG_ATTR_START) {
                if has_ignore_word(&attribute_text(&lines, index)) {
                    hits.push(Hit::new(path, number, "I1", attribute));
                }
                continue;
            }
            if !attribute.starts_with(IGNORE_START) {
                continue;
            }
            let Some(reason) = reason_of(attribute) else {
                hits.push(Hit::new(path, number, "I1", attribute));
                continue;
            };
            let Some(kind_index) = kinds.iter().position(|k| k.reason == reason) else {
                hits.push(Hit::new(path, number, "I2", attribute));
                continue;
            };
            counts[kind_index] += 1;
            let kind = &kinds[kind_index];
            let name = test_name(&lines, index).unwrap_or("");
            if !name.starts_with(kind.name_start) {
                hits.push(Hit::new(path, number, "I3", name));
            }
            if !kind.places.iter().any(|place| in_place(path, place)) {
                hits.push(Hit::new(path, number, "I4", path));
            }
        }
    }
    for (kind, count) in kinds.iter().zip(&counts) {
        let literal = format!("\"{}\"", kind.variable);
        if *count == 0 {
            hits.push(Hit::new("", 0, "I5", kind.reason));
        }
        let named = sources.iter().any(|(path, text)| {
            kind.places.iter().any(|place| in_place(path, place)) && text.contains(&literal)
        });
        if !named {
            hits.push(Hit::new("", 0, "I6", kind.variable));
        }
    }
    (hits, counts)
}

#[test]
fn ignored_tests_follow_the_registry() {
    let sources = read_sources(&root());
    let (hits, counts) = check(&sources, &KINDS);
    for (kind, count) in KINDS.iter().zip(&counts) {
        println!("{}: {count} tests", kind.reason);
        println!("  needs: {}", kind.needs);
        println!("  run: {}", kind.run);
    }
    let lines: Vec<String> = hits
        .iter()
        .map(|h| format!("{}:{}: {} {}", h.path, h.line, h.tag, h.text))
        .collect();
    assert!(
        lines.is_empty(),
        "ignored tests break the registry:\n{}",
        lines.join("\n")
    );
}

/// Path of a made-up local data test, of a made-up receiver test, of a made-up picture
/// test and of a made-up test that makes the world map.
const LOCAL_PATH: &str = "crates/rtklib2-formats/tests/a.rs";
const RECEIVER_PATH: &str = "crates/rtklib2-stream/tests/receiver.rs";
const PICTURE_PATH: &str = "crates/rtklib2-gui/src/app/guide_images.rs";
const WORLD_PATH: &str = "crates/rtklib2-gui/src/map/world_build.rs";

/// Made-up sources that follow the registry: one test of each kind, and its variable.
fn good_sources() -> Vec<(String, String)> {
    let local = format!(
        "const VARIABLE: &str = \"RTKLIB2_LOCAL_TESTDATA\";\n#[test]\n#[ignore = \"local data\"]\nfn {LOCAL_TEST_NAME}one() {{}}\n"
    );
    let receiver = "const PORT: &str = \"RTKLIB2_RECEIVER_PORT\";\n#[ignore = \"needs a receiver on a serial port\"]\n// A comment between.\n#[test]\nfn receiver_one() {}\n";
    let picture = "const OUTPUT: &str = \"RTKLIB2_GUIDE_IMAGES\";\n#[test]\n#[ignore = \"draws pictures for the guide\"]\nfn picture_one() {}\n";
    let world = "const SOURCES: &str = \"RTKLIB2_WORLD_SOURCES\";\n#[test]\n#[ignore = \"makes the built-in world map\"]\nfn world_map_one() {}\n";
    vec![
        (LOCAL_PATH.to_string(), local),
        (RECEIVER_PATH.to_string(), receiver.to_string()),
        (PICTURE_PATH.to_string(), picture.to_string()),
        (WORLD_PATH.to_string(), world.to_string()),
    ]
}

/// The tags of the hits, in order.
fn tags(hits: &[Hit]) -> Vec<&'static str> {
    hits.iter().map(|h| h.tag).collect()
}

#[test]
fn good_test_gives_no_hit() {
    let (hits, counts) = check(&good_sources(), &KINDS);
    assert_eq!(hits, Vec::new());
    assert_eq!(counts, vec![1, 1, 1, 1]);
}

#[test]
fn bare_ignore_is_refused() {
    let mut sources = good_sources();
    sources[0].1 = sources[0]
        .1
        .replace("#[ignore = \"local data\"]", "#[ignore]");
    let (hits, _) = check(&sources, &KINDS);
    assert_eq!(hits[0], Hit::new(LOCAL_PATH, 3, "I1", "#[ignore]"));
    assert_eq!(tags(&hits), ["I1", "I5"]);
}

#[test]
fn unknown_reason_is_refused() {
    let mut sources = good_sources();
    sources[0].1 = sources[0].1.replace("local data\"]", "slow\"]");
    let (hits, _) = check(&sources, &KINDS);
    assert_eq!(
        hits[0],
        Hit::new(LOCAL_PATH, 3, "I2", "#[ignore = \"slow\"]")
    );
    assert_eq!(tags(&hits), ["I2", "I5"]);
}

#[test]
fn wrong_name_start_is_refused() {
    let mut sources = good_sources();
    sources[0].1 = sources[0].1.replace("local_one", "site_one");
    let (hits, _) = check(&sources, &KINDS);
    assert_eq!(hits, vec![Hit::new(LOCAL_PATH, 3, "I3", "site_one")]);
}

#[test]
fn wrong_place_is_refused() {
    let mut sources = good_sources();
    sources[0].0 = "crates/rtklib2-core/tests/a.rs".to_string();
    let (hits, _) = check(&sources, &KINDS);
    let place = "crates/rtklib2-core/tests/a.rs";
    assert_eq!(hits[0], Hit::new(place, 3, "I4", place));
    assert_eq!(tags(&hits), ["I4", "I6"]);
}

#[test]
fn unused_kind_is_reported() {
    let mut sources = good_sources();
    sources.remove(1);
    let (hits, counts) = check(&sources, &KINDS);
    assert_eq!(counts, vec![1, 0, 1, 1]);
    assert_eq!(
        hits[0],
        Hit::new("", 0, "I5", "needs a receiver on a serial port")
    );
}

#[test]
fn missing_variable_is_reported() {
    let mut sources = good_sources();
    sources[1].1 = sources[1]
        .1
        .replace("RTKLIB2_RECEIVER_PORT", "RTKLIB2_PORT");
    let (hits, _) = check(&sources, &KINDS);
    assert_eq!(hits, vec![Hit::new("", 0, "I6", "RTKLIB2_RECEIVER_PORT")]);
}

#[test]
fn attribute_inside_a_string_is_not_read() {
    let mut sources = good_sources();
    sources[0]
        .1
        .push_str("let text = \"#[ignore] and #[ignore = \\\"slow\\\"]\";\n");
    let (hits, counts) = check(&sources, &KINDS);
    assert_eq!(hits, Vec::new());
    assert_eq!(counts, vec![1, 1, 1, 1]);
}

#[test]
fn name_is_read_only_after_attributes_and_comments() {
    let mut sources = good_sources();
    sources[0].1 = sources[0].1.replace(
        "fn local_one() {}",
        "pub fn site_one() {}\nfn local_two() {}",
    );
    let (hits, _) = check(&sources, &KINDS);
    assert_eq!(hits, vec![Hit::new(LOCAL_PATH, 3, "I3", "")]);
}

/// The two forms of an ignore inside `cfg_attr`: one line, and split over lines.
const CFG_ATTR_FORMS: [&str; 2] = [
    "#[cfg_attr(unix, ignore = \"local data\")]",
    "#[cfg_attr(\n    unix,\n    ignore\n)]",
];

#[test]
fn ignore_inside_cfg_attr_is_refused() {
    for form in CFG_ATTR_FORMS {
        let mut sources = good_sources();
        sources[0].1 = sources[0].1.replace("#[ignore = \"local data\"]", form);
        let (hits, counts) = check(&sources, &KINDS);
        let first = form.lines().next().expect("first line");
        assert_eq!(hits[0], Hit::new(LOCAL_PATH, 3, "I1", first), "{form}");
        assert_eq!(tags(&hits), ["I1", "I5"], "{form}");
        assert_eq!(counts, vec![0, 1, 1, 1], "{form}");
    }
}

#[test]
fn cfg_attr_without_ignore_gives_no_hit() {
    let mut sources = good_sources();
    sources[0].1 = sources[0].1.replace(
        "#[test]\n",
        "#[test]\n#[cfg_attr(unix, allow(clippy::ignored_unit_patterns, reason = \"x\"))]\n",
    );
    let (hits, counts) = check(&sources, &KINDS);
    assert_eq!(hits, Vec::new());
    assert_eq!(counts, vec![1, 1, 1, 1]);
}

#[test]
fn variable_only_in_a_comment_is_reported() {
    let mut sources = good_sources();
    sources[1].1 = sources[1].1.replace(
        "const PORT: &str = \"RTKLIB2_RECEIVER_PORT\";",
        "// RTKLIB2_RECEIVER_PORT names the port.",
    );
    let (hits, _) = check(&sources, &KINDS);
    assert_eq!(hits, vec![Hit::new("", 0, "I6", "RTKLIB2_RECEIVER_PORT")]);
}
