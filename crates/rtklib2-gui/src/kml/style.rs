//! The styles of a KML file: what colour and how wide the file wants a shape.
//!
//! A `Placemark` takes a shared style by `styleUrl` `#id`, through a `StyleMap` to its
//! `normal` pair, and its own `Style` wins property by property (KML 2.3, 6.4; KML 2.2,
//! 12.3). An address of another file is not opened.

use std::collections::{HashMap, HashSet};

use roxmltree::Node;

use super::{child, text_of};

/// The width of a line when the file gives none (points): the one of the program.
pub(crate) const WIDTH_DEFAULT: f32 = 1.5;
/// The narrowest line that is drawn (points).
const WIDTH_MIN: f32 = 1.0;
/// The widest line that is drawn (points).
const WIDTH_MAX: f32 = 10.0;

/// The most styles that are passed on the way from a `styleUrl` to the last one (start
/// value, `untested`).
const STEPS_MAX: usize = 8;

/// The longest address that is looked up (bytes; start value, `untested`). A lookup costs
/// the length of the address, and many places may pass one long link of a map.
const ADDRESS_BYTES_MAX: usize = 1_000;

/// The digits of a colour.
const COLOR_DIGITS: usize = 8;

/// An icon in this colour is not tinted: it counts as not given.
const WHITE: [u8; 4] = [0xff; 4];

/// Red, green, blue, alpha. `None`: the file says nothing, or white for an icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) icon: Option<[u8; 4]>,
    pub(crate) line: Option<[u8; 4]>,
    pub(crate) area: Option<[u8; 4]>,
    /// The width of a line (points).
    pub(crate) width: f32,
    pub(crate) fill: bool,
    pub(crate) outline: bool,
}

/// The properties that one style gives.
#[derive(Clone, Copy, Default)]
struct Given {
    icon: Option<[u8; 4]>,
    line: Option<[u8; 4]>,
    area: Option<[u8; 4]>,
    width: Option<f32>,
    fill: Option<bool>,
    outline: Option<bool>,
}

impl Given {
    /// These properties, and those of `under` where these say nothing.
    fn over(self, under: Given) -> Given {
        Given {
            icon: self.icon.or(under.icon),
            line: self.line.or(under.line),
            area: self.area.or(under.area),
            width: self.width.or(under.width),
            fill: self.fill.or(under.fill),
            outline: self.outline.or(under.outline),
        }
    }
}

/// A `Style`, or a `StyleMap` with what its `normal` pair says.
#[derive(Clone, Copy, Default)]
struct Entry<'a> {
    given: Given,
    /// The `styleUrl` that the pair goes on to.
    next: Option<&'a str>,
    /// A map without a `normal` pair leads to no style.
    lost: bool,
}

/// The shared styles of a file.
#[derive(Default)]
pub(super) struct Styles<'a> {
    by_id: HashMap<&'a str, Entry<'a>>,
    /// The addresses that led to no style, each once.
    missing: HashSet<&'a str>,
}

impl<'a> Styles<'a> {
    /// Keeps the node when it is a style with an `id`. The first one with an `id` wins.
    pub(super) fn add(&mut self, node: Node<'a, '_>) {
        if let (Some(entry), Some(id)) = (entry_of(node), node.attribute("id")) {
            self.by_id.entry(id).or_insert(entry);
        }
    }

    /// The addresses of styles that are not in the file.
    pub(super) fn missing(&self) -> usize {
        self.missing.len()
    }

    /// The look of a `Placemark`.
    pub(super) fn look(&mut self, placemark: Node<'a, '_>) -> Look {
        let shared = url_of(placemark).map(|url| self.shared(url));
        let own = placemark.children().filter_map(entry_of).next();
        let own = own.map(|entry| match entry.next {
            Some(url) => entry.given.over(self.shared(url)),
            None => entry.given,
        });
        let given = own.unwrap_or_default().over(shared.unwrap_or_default());
        Look {
            icon: given.icon,
            line: given.line,
            area: given.area,
            width: given.width.unwrap_or(WIDTH_DEFAULT),
            fill: given.fill.unwrap_or(true),
            outline: given.outline.unwrap_or(true),
        }
    }

    /// What the style at `url` gives; nothing, and counted, when there is none.
    fn shared(&mut self, url: &'a str) -> Given {
        self.follow(url).unwrap_or_else(|| {
            self.missing.insert(url);
            Given::default()
        })
    }

    /// `None` for an address of another file, of no style or that is too long, and for
    /// maps that go on for too long.
    fn follow(&self, mut url: &'a str) -> Option<Given> {
        let mut given = Given::default();
        for _ in 0..STEPS_MAX {
            if url.len() > ADDRESS_BYTES_MAX {
                return None;
            }
            let entry = self.by_id.get(url.strip_prefix('#')?)?;
            if entry.lost {
                return None;
            }
            given = given.over(entry.given);
            match entry.next {
                None => return Some(given),
                Some(next) => url = next,
            }
        }
        None
    }
}

/// The text of the `styleUrl` right inside `node`.
fn url_of<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let url = child(node, "styleUrl")?.text()?.trim();
    (!url.is_empty()).then_some(url)
}

/// The entry of a `Style` or `StyleMap` element; `None` for another node.
fn entry_of<'a>(node: Node<'a, '_>) -> Option<Entry<'a>> {
    match node.tag_name().name() {
        "Style" => Some(Entry {
            given: given_of(node),
            ..Entry::default()
        }),
        "StyleMap" => {
            let normal = node.children().find(|pair| {
                pair.tag_name().name() == "Pair"
                    && child(*pair, "key").is_some_and(|key| text_of(key).trim() == "normal")
            });
            Some(match normal {
                Some(pair) => match child(pair, "Style") {
                    Some(style) => Entry {
                        given: given_of(style),
                        ..Entry::default()
                    },
                    None => Entry {
                        next: url_of(pair),
                        ..Entry::default()
                    },
                },
                None => Entry {
                    lost: true,
                    ..Entry::default()
                },
            })
        }
        _ => None,
    }
}

/// What a `Style` element gives.
fn given_of(style: Node) -> Given {
    let mut given = Given::default();
    for part in style.children().filter(Node::is_element) {
        let value = |name| child(part, name).map(text_of);
        match part.tag_name().name() {
            "IconStyle" => {
                given.icon = value("color")
                    .and_then(|c| color(&c))
                    .filter(|c| *c != WHITE);
            }
            "LineStyle" => {
                given.line = value("color").and_then(|c| color(&c));
                given.width = value("width")
                    .and_then(|w| w.trim().parse::<f32>().ok())
                    .filter(|w| w.is_finite())
                    .map(|w| w.clamp(WIDTH_MIN, WIDTH_MAX));
            }
            "PolyStyle" => {
                given.area = value("color").and_then(|c| color(&c));
                given.fill = value("fill").and_then(|v| switch(&v));
                given.outline = value("outline").and_then(|v| switch(&v));
            }
            _ => {}
        }
    }
    given
}

/// Eight hexadecimal digits, alpha, blue, green, red (KML 2.2, 16.8.1).
fn color(text: &str) -> Option<[u8; 4]> {
    let text = text.trim();
    if text.len() != COLOR_DIGITS || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [alpha, blue, green, red] = u32::from_str_radix(text, 16).ok()?.to_be_bytes();
    Some([red, green, blue, alpha])
}

fn switch(text: &str) -> Option<bool> {
    match text.trim() {
        "0" | "false" => Some(false),
        "1" | "true" => Some(true),
        _ => None,
    }
}
