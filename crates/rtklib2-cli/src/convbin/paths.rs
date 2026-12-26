// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! File lists and output names of `convbin`.

use std::path::MAIN_SEPARATOR;

use rtklib2_core::sat::System;
pub(super) use rtklib2_stream::patterns::expand;
use rtklib2_stream::rinex_files::{RINEX_FILES, default_names};

use super::args::OUTPUT_COUNT;

#[cfg(test)]
use super::temp_dir;

/// Station suffixes of the default names (RTKLIB-EX values). The SBAS log, the last
/// one, takes its extension.
const STATION_SUFFIXES: [&str; OUTPUT_COUNT] = ["O", "N", "G", "H", "Q", "L", "C", "I", "sbs"];

/// Output names before keywords, including `-d`, as RTKLIB-EX makes them.
/// Explicit empty names suppress their file and also disable the input defaults.
pub(super) fn output_names(
    input: &str,
    outputs: &[Option<String>; OUTPUT_COUNT],
    station: &str,
    folder: &str,
    version: u16,
    systems: &[System],
) -> [String; OUTPUT_COUNT] {
    let default = outputs.iter().all(Option::is_none);
    let defaults = default_names(input, version);
    // A version with `None` has one navigation file, for all systems.
    let mixed_only = defaults.contains(&None);
    std::array::from_fn(|index| {
        let suffix = STATION_SUFFIXES[index];
        let mut name = if let Some(name) = &outputs[index] {
            name.clone()
        } else if defaults[index].is_none() {
            String::new()
        } else if !station.is_empty() {
            if index == OUTPUT_COUNT - 1 {
                format!("%r%n0_%y.{}", RINEX_FILES[index].extension())
            } else {
                let suffix = if index == 1 && mixed_only && systems != [System::Gps] {
                    "P"
                } else {
                    suffix
                };
                format!("%r%n0.%y{suffix}")
            }
        } else if default {
            defaults[index].clone().unwrap_or_default()
        } else {
            String::new()
        };
        if !folder.is_empty() && !name.is_empty() {
            let file = name.rsplit(MAIN_SEPARATOR).next().unwrap_or(&name);
            name = format!("{folder}{MAIN_SEPARATOR}{file}");
        }
        name
    })
}

/// Adds `_` only when output and input texts are equal. File identity is checked
/// by the caller afterward.
pub(super) fn with_suffix(name: &str, input_path: &str) -> String {
    if name == input_path {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The comparison is by text, before file identity. Source: RTKLIB-EX source,
    /// read.
    #[test]
    fn suffix_when_texts_are_equal() {
        assert_eq!(with_suffix("log.ubx", "log.ubx"), "log.ubx_");
        assert_eq!(with_suffix("./log.ubx", "log.ubx"), "./log.ubx");
        assert_eq!(with_suffix("x.obs", "*.ubx"), "x.obs");
    }

    /// Expected names by hand from the output rules of RTKLIB-EX (source, read).
    #[test]
    fn default_names_as_c() {
        let absent = Default::default();
        let systems = [System::Gps, System::Glonass];
        assert_eq!(
            output_names("dir/log.ubx", &absent, "", "", 304, &systems),
            [
                "dir/log.obs",
                "dir/log.nav",
                "",
                "",
                "",
                "",
                "",
                "",
                "dir/log.sbs",
            ]
        );
        assert_eq!(
            output_names("dir/log.ubx", &absent, "", "", 211, &systems),
            [
                "dir/log.obs",
                "dir/log.nav",
                "dir/log.gnav",
                "dir/log.hnav",
                "dir/log.qnav",
                "dir/log.lnav",
                "dir/log.cnav",
                "dir/log.inav",
                "dir/log.sbs",
            ]
        );
        for (input, obs) in [
            ("log", "log.obs"),
            ("a.b/log", "a.obs"),
            ("x*y.ubx", "x0y.obs"),
        ] {
            assert_eq!(output_names(input, &absent, "", "", 304, &systems)[0], obs);
        }
        assert_eq!(
            output_names("log.ubx", &absent, "ABCD", "", 304, &systems),
            [
                "%r%n0.%yO",
                "%r%n0.%yP",
                "",
                "",
                "",
                "",
                "",
                "",
                "%r%n0_%y.sbs",
            ]
        );
        assert_eq!(
            output_names("log.ubx", &absent, "ABCD", "", 304, &[System::Gps])[1],
            "%r%n0.%yN"
        );
        assert_eq!(
            output_names("log.ubx", &absent, "ABCD", "", 211, &systems),
            [
                "%r%n0.%yO",
                "%r%n0.%yN",
                "%r%n0.%yG",
                "%r%n0.%yH",
                "%r%n0.%yQ",
                "%r%n0.%yL",
                "%r%n0.%yC",
                "%r%n0.%yI",
                "%r%n0_%y.sbs",
            ]
        );
        let mut given: [Option<String>; OUTPUT_COUNT] = Default::default();
        given[1] = Some("given.nav".to_owned());
        assert_eq!(
            output_names("log.ubx", &given, "", "", 211, &systems),
            ["", "given.nav", "", "", "", "", "", "", "",]
        );
        given[1] = Some(String::new());
        assert!(
            output_names("log.ubx", &given, "", "", 304, &systems)
                .iter()
                .all(String::is_empty)
        );
    }

    /// Folder text replaces the folder of every non-empty name. Source: RTKLIB-EX
    /// source, read.
    #[test]
    fn folder_replaces_the_folder_part() {
        let mark = MAIN_SEPARATOR;
        let mut given: [Option<String>; OUTPUT_COUNT] = Default::default();
        given[0] = Some("x.obs".to_owned());
        given[1] = Some(String::new());
        given[2] = Some(format!("sub{mark}y.nav"));
        let names = output_names("log.ubx", &given, "", "", 304, &[]);
        assert_eq!(
            &names[..3],
            &["x.obs".to_owned(), String::new(), format!("sub{mark}y.nav")]
        );
        let names = output_names("log.ubx", &given, "", "out", 304, &[]);
        assert_eq!(
            &names[..3],
            &[
                format!("out{mark}x.obs"),
                String::new(),
                format!("out{mark}y.nav")
            ]
        );
        assert!(names[3..].iter().all(String::is_empty));
    }

    /// Expected names by hand from the file list rule of RTKLIB-EX (source, read);
    /// regular files only. Known difference KD-CB4 of the module documentation of
    /// `convbin/mod.rs`: the directory `e.ubx` is left out and the 1025 files at
    /// the end are all listed; RTKLIB-EX keeps directory entries and drops matches
    /// above 1024.
    #[test]
    fn expand_matches_as_c() {
        let dir = temp_dir::TempDir::new("expand");
        let folder = dir.file("");
        for name in ["A.ubx", "b.UBX", "C2.ubx", ".c.ubx", "d.txt"] {
            std::fs::write(folder.join(name), []).unwrap();
        }
        std::fs::create_dir(folder.join("e.ubx")).unwrap();
        let prefix = format!(
            "{}{mark}",
            folder.display(),
            mark = std::path::MAIN_SEPARATOR
        );
        for (pattern, names) in [
            ("*.ubx", vec!["A.ubx", "C2.ubx", "b.UBX"]),
            ("a*", vec!["A.ubx"]),
            ("B.ubx", vec!["b.UBX"]),
            ("*2*", vec!["C2.ubx"]),
            ("x", vec![]),
        ] {
            let expected: Vec<_> = names.iter().map(|name| format!("{prefix}{name}")).collect();
            assert_eq!(expand(&format!("{prefix}{pattern}")).unwrap(), expected);
        }
        assert!(
            expand(&format!("{prefix}missing/*.ubx"))
                .unwrap()
                .is_empty()
        );
        // Known difference KD-CB4 of the module documentation of `convbin/mod.rs`:
        // one above the 1024 matches that RTKLIB-EX keeps; no cap here.
        const FILE_COUNT: usize = 1025;
        for index in 0..FILE_COUNT {
            std::fs::write(folder.join(format!("{index:04}.part")), []).unwrap();
        }
        let all = expand(&format!("{prefix}*.part")).unwrap();
        assert_eq!(all.len(), FILE_COUNT);
        assert_eq!(all.first().unwrap(), &format!("{prefix}0000.part"));
        assert_eq!(all.last().unwrap(), &format!("{prefix}1024.part"));
    }
}
