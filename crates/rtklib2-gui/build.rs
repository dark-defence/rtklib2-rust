//! Puts the icon into the program file, for Windows with the MSVC tools only.
//!
//! The linker of MSVC takes a `.res` file by itself, so no resource compiler
//! is needed. This script writes that file from the PNG pictures. The layout is
//! that of Microsoft, "Resource File Formats": `RESOURCEHEADER` before each
//! entry, then `NEWHEADER` and one `RESDIR` for each picture in the entry that
//! makes the pictures one icon. All numbers are little endian.

use std::path::PathBuf;
use std::{env, fs};

/// The pictures of the icon, small to large.
const PICTURES: [&str; 4] = [
    "assets/icon_16.png",
    "assets/icon_32.png",
    "assets/icon_48.png",
    "assets/icon_256.png",
];

/// Bytes of the header of an entry, when type and name are numbers.
const HEADER_BYTES: u32 = 32;

/// Mark in front of a type or a name that is a number.
const NUMBER: u16 = 0xFFFF;

/// Type of an entry with one picture (`RT_ICON`).
const ICON: u16 = 3;

/// Type of the entry that makes pictures one icon (`RT_GROUP_ICON`).
const GROUP_ICON: u16 = 14;

/// The kind of resource in `NEWHEADER` that is an icon.
const KIND_ICON: u16 = 1;

/// Bits of one pixel of the pictures.
const BITS: u16 = 32;

/// Each entry starts at a multiple of this many bytes.
const ALIGNMENT: usize = 4;

/// Where the width stands in a PNG file, as 4 bytes, big endian.
const PNG_WIDTH: std::ops::Range<usize> = 16..20;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    for picture in PICTURES {
        println!("cargo::rerun-if-changed={picture}");
    }
    let is = |name: &str, value: &str| env::var(name).is_ok_and(|found| found == value);
    if !is("CARGO_CFG_TARGET_OS", "windows") || !is("CARGO_CFG_TARGET_ENV", "msvc") {
        return;
    }
    let pictures = PICTURES.map(|path| fs::read(path).expect("a picture of the icon"));
    let folder = env::var_os("OUT_DIR").expect("Cargo names the output folder");
    let path = PathBuf::from(folder).join("icon.res");
    fs::write(&path, resource_file(&pictures)).expect("the resource file of the icon");
    println!("cargo::rustc-link-arg-bins={}", path.display());
}

/// The resource file: the empty entry that marks the 32-bit form, one entry
/// for each picture, then the entry of the icon.
fn resource_file(pictures: &[Vec<u8>]) -> Vec<u8> {
    let mut file = Vec::new();
    entry(&mut file, 0, 0, &[]);
    let mut group: Vec<u8> = [0, KIND_ICON, length(pictures.len())]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    for (number, picture) in (1..).zip(pictures) {
        entry(&mut file, ICON, number, picture);
        let width = picture[PNG_WIDTH].try_into().expect("four bytes of width");
        // The low byte: a width of 256 pixels is written as 0.
        let side = u32::from_be_bytes(width).to_le_bytes()[0];
        // Width, height, no colour table, a reserved byte, then one plane.
        group.extend([side, side, 0, 0]);
        group.extend([1, BITS].into_iter().flat_map(u16::to_le_bytes));
        group.extend(length::<u32>(picture.len()).to_le_bytes());
        group.extend(number.to_le_bytes());
    }
    entry(&mut file, GROUP_ICON, 1, &group);
    file
}

/// Adds one entry: its header, its data and zeros up to the alignment.
fn entry(file: &mut Vec<u8>, kind: u16, number: u16, data: &[u8]) {
    file.extend(length::<u32>(data.len()).to_le_bytes());
    file.extend(HEADER_BYTES.to_le_bytes());
    file.extend(
        [NUMBER, kind, NUMBER, number]
            .into_iter()
            .flat_map(u16::to_le_bytes),
    );
    // Data version, memory flags, language, version and characteristics.
    file.extend([0; 16]);
    file.extend_from_slice(data);
    file.resize(file.len().next_multiple_of(ALIGNMENT), 0);
}

/// A count or a size as the number type of its field.
fn length<T: TryFrom<usize>>(value: usize) -> T {
    T::try_from(value).ok().expect("the pictures are small")
}
