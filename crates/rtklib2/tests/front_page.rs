//! Guard: the picture links of `README.md` work wherever the page is shown.
//!
//! The page is read on GitHub, on crates.io and from release archives, so a picture of
//! this project has a full URL that names one commit. The test reads `README.md` and the
//! folder `guide/images/` by `std::fs`; it opens no link. The rules:
//!
//! * F1: each picture of the page (an `img` tag or a Markdown picture) is a badge of
//!   `img.shields.io` or a picture URL:
//!   `https://raw.githubusercontent.com/dark-defence/rtklib2-rust/<commit>/guide/images/<file>`.
//! * F2: each `guide/images/` in the page stands in such a URL, so a link to a picture
//!   has that form too.
//! * F3: the file of a picture URL is in the folder, and each file of the folder is used.
//! * F4: all picture URLs name one commit, by 40 hex digits.
//! * F5: each picture of the page has a text that says what it shows.
//!
//! With no folder and no picture URL the test passes.

use std::collections::BTreeSet;
use std::fs;

mod common;

use common::{root, walk};

/// The page that the test reads.
const PAGE: &str = "README.md";

/// Folder of the pictures, from the root.
const IMAGE_DIR: &str = "guide/images";

/// Start of a picture URL, before the commit.
const RAW_BASE: &str = "https://raw.githubusercontent.com/dark-defence/rtklib2-rust/";

/// Start of a badge, the only picture from another place.
const BADGE_BASE: &str = "https://img.shields.io/";

/// Hex digits of a full commit hash.
const HASH_LENGTH: usize = 40;

/// One picture of the page: its source and its text.
#[derive(Debug, PartialEq)]
struct Picture<'a> {
    source: &'a str,
    text: &'a str,
}

/// The value of the attribute `name` of an HTML tag, or nothing.
fn attribute<'a>(tag: &'a str, name: &str) -> &'a str {
    let start = format!("{name}=\"");
    tag.match_indices(&start)
        .find(|(at, _)| tag[..*at].ends_with(|c: char| c.is_ascii_whitespace()))
        .map(|(at, _)| &tag[at + start.len()..])
        .and_then(|rest| rest.split_once('"'))
        .map_or("", |(value, _)| value)
}

/// The pictures of the page: the `img` tags, then the Markdown pictures.
fn pictures(page: &str) -> Vec<Picture<'_>> {
    let tags = page.split("<img").skip(1).map(|rest| {
        let tag = rest.split_once('>').map_or(rest, |(tag, _)| tag);
        Picture {
            source: attribute(tag, "src"),
            text: attribute(tag, "alt"),
        }
    });
    let marks = page.split("![").skip(1).filter_map(|rest| {
        let (text, tail) = rest.split_once(']')?;
        let (source, _) = tail.strip_prefix('(')?.split_once(')')?;
        Some(Picture { source, text })
    });
    tags.chain(marks).collect()
}

/// The commit and the file of a picture URL, or nothing for another source.
fn pinned(source: &str) -> Option<(&str, &str)> {
    let (commit, path) = source.strip_prefix(RAW_BASE)?.split_once('/')?;
    let file = path.strip_prefix(IMAGE_DIR)?.strip_prefix('/')?;
    let hash = commit.len() == HASH_LENGTH && commit.bytes().all(|b| b.is_ascii_hexdigit());
    (hash && !file.is_empty()).then_some((commit, file))
}

/// The messages of the rules F1 to F5. `files` are the file names of the folder.
fn check(page: &str, files: &[String]) -> Vec<String> {
    let mut messages = Vec::new();
    let mut commits = BTreeSet::new();
    for picture in pictures(page) {
        let source = picture.source;
        if pinned(source).is_none() && !source.starts_with(BADGE_BASE) {
            messages.push(format!("F1: picture source {source:?} is not allowed"));
        }
        if picture.text.trim().is_empty() {
            messages.push(format!("F5: picture {source:?} has no text"));
        }
    }
    let mut used = BTreeSet::new();
    let folder = format!("{IMAGE_DIR}/");
    for (at, _) in page.match_indices(&folder) {
        let start = page[..at]
            .rfind(['"', '(', ' ', '\n', '<'])
            .map_or(0, |i| i + 1);
        let tail = &page[start..];
        let end = tail.find(['"', ')', ' ', '\n', '>']).unwrap_or(tail.len());
        match pinned(&tail[..end]) {
            Some((commit, file)) => {
                commits.insert(commit);
                used.insert(file);
                if !files.iter().any(|f| f == file) {
                    messages.push(format!("F3: no file {folder}{file}"));
                }
            }
            None => messages.push(format!("F2: {:?} is no picture URL", &tail[..end])),
        }
    }
    for file in files.iter().filter(|f| !used.contains(f.as_str())) {
        messages.push(format!("F3: {folder}{file} is not used"));
    }
    if commits.len() > 1 {
        messages.push(format!("F4: more than one commit: {commits:?}"));
    }
    messages
}

#[test]
fn pictures_of_the_front_page_have_working_links() {
    let root = root();
    let page = fs::read_to_string(root.join(PAGE)).expect("read the page");
    let mut paths = Vec::new();
    if root.join(IMAGE_DIR).is_dir() {
        walk(&root, IMAGE_DIR, |_| true, &mut paths);
    }
    paths.sort();
    let folder = format!("{IMAGE_DIR}/");
    let files: Vec<String> = paths.iter().map(|p| p.replacen(&folder, "", 1)).collect();
    let messages = check(&page, &files);
    assert!(
        messages.is_empty(),
        "picture links of {PAGE}:\n{}",
        messages.join("\n")
    );
}

/// A made-up commit hash, and a second one.
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const OTHER_COMMIT: &str = "89abcdef0123456789abcdef0123456789abcdef";

/// A made-up picture URL.
fn url(commit: &str, file: &str) -> String {
    format!("{RAW_BASE}{commit}/{IMAGE_DIR}/{file}")
}

/// A made-up `img` tag.
fn tag(source: &str) -> String {
    format!("<img src=\"{source}\" width=\"9\" alt=\"Words\">\n")
}

/// The rule ids of the messages for a made-up page and folder.
fn rules(page: &str, files: &[&str]) -> Vec<String> {
    let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
    check(page, &files)
        .iter()
        .map(|m| m[..2].to_string())
        .collect()
}

#[test]
fn good_page_gives_no_message() {
    let page = format!(
        "{}{}![Badge](https://img.shields.io/badge/a-b)\n[Text](https://example.org)\n",
        tag(&url(COMMIT, "a.png")),
        tag(&url(COMMIT, "b.svg"))
    );
    assert!(rules(&page, &["a.png", "b.svg"]).is_empty());
    assert!(rules("Text with no picture.\n", &[]).is_empty());
    assert!(rules("`#![forbid(unsafe_code)]`\n", &[]).is_empty());
}

#[test]
fn other_source_is_refused() {
    for source in [
        "https://example.org/a.png",
        "a.png",
        &url("main", "a.png"),
        &url(&COMMIT[1..], "a.png"),
    ] {
        let found = rules(&tag(source), &[]);
        assert_eq!(found.first().map(String::as_str), Some("F1"), "{source}");
    }
    let mark = "![Words](https://example.org/a.png)";
    assert_eq!(rules(mark, &[]), ["F1"]);
}

#[test]
fn plain_link_to_a_picture_is_refused() {
    let page = "[Picture](guide/images/a.png)\n";
    assert_eq!(rules(page, &["a.png"]), ["F2", "F3"]);
    let relative = tag("guide/images/a.png");
    assert_eq!(rules(&relative, &["a.png"]), ["F1", "F2", "F3"]);
    let after = tag(&url(COMMIT, "a.png")) + page;
    assert_eq!(rules(&after, &["a.png"]), ["F2"]);
}

#[test]
fn missing_and_unused_files_are_reported() {
    let page = tag(&url(COMMIT, "a.png"));
    assert_eq!(rules(&page, &[]), ["F3"]);
    assert_eq!(rules(&page, &["a.png", "b.png"]), ["F3"]);
    let link = format!("[Picture]({})\n", url(COMMIT, "a.png"));
    assert!(rules(&link, &["a.png"]).is_empty());
}

#[test]
fn second_commit_is_refused() {
    let page = tag(&url(COMMIT, "a.png")) + &tag(&url(OTHER_COMMIT, "b.png"));
    assert_eq!(rules(&page, &["a.png", "b.png"]), ["F4"]);
}

#[test]
fn picture_without_text_is_refused() {
    let source = url(COMMIT, "a.png");
    for page in [
        format!("<img src=\"{source}\">"),
        format!("<img src=\"{source}\" alt=\" \">"),
        format!("<img\n  src=\"{source}\"\n  data-alt=\"x\">"),
        format!("![]({source})"),
    ] {
        assert_eq!(rules(&page, &["a.png"]), ["F5"], "{page}");
    }
}
