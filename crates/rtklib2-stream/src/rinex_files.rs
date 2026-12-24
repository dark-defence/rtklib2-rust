// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The output files of a conversion of receiver data to RINEX: their names.

use rtklib2_formats::rinex::NavFileKind;

/// Last RINEX version, times 100, with a navigation file of its own for each system in
/// the default names (RTKLIB-EX value).
const SEPARATE_NAV_VERSION: u16 = 299;

/// One file of a conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RinexFile {
    /// The observation file.
    Observation,
    /// A navigation file.
    Navigation(NavFileKind),
    /// The log of the SBAS messages.
    SbasLog,
}

/// The files of a conversion, in the order of the output options of the program
/// `convbin`. Every array of this module with one item for each file has this order.
pub const RINEX_FILES: [RinexFile; 9] = [
    RinexFile::Observation,
    RinexFile::Navigation(NavFileKind::Mixed),
    RinexFile::Navigation(NavFileKind::Glonass),
    RinexFile::Navigation(NavFileKind::Sbas),
    RinexFile::Navigation(NavFileKind::Qzss),
    RinexFile::Navigation(NavFileKind::Galileo),
    RinexFile::Navigation(NavFileKind::BeiDou),
    RinexFile::Navigation(NavFileKind::NavIc),
    RinexFile::SbasLog,
];

impl RinexFile {
    /// The extension of the default name, without the dot (RTKLIB-EX values).
    pub fn extension(self) -> &'static str {
        match self {
            RinexFile::Observation => "obs",
            RinexFile::Navigation(NavFileKind::Glonass) => "gnav",
            RinexFile::Navigation(NavFileKind::Sbas) => "hnav",
            RinexFile::Navigation(NavFileKind::Qzss) => "qnav",
            RinexFile::Navigation(NavFileKind::Galileo) => "lnav",
            RinexFile::Navigation(NavFileKind::BeiDou) => "cnav",
            RinexFile::Navigation(NavFileKind::NavIc) => "inav",
            // The mixed file. The type of the kinds is open to new ones.
            RinexFile::Navigation(_) => "nav",
            RinexFile::SbasLog => "sbs",
        }
    }
}

/// The default names of the files of a conversion of `input`, in the order of
/// [`RINEX_FILES`]: `<stem>.<extension>`, or `None` when the RINEX version (times 100, for
/// example 304) has no such file. Navigation files of one system exist only up to
/// version 2.99.
///
/// The stem is `input` up to its last dot, with each `*` of a file pattern read as `0`.
/// The rule is that of RTKLIB-EX and looks at the whole text: a dot in a folder name ends
/// the stem when the file name has none (`a.b/log` gives `a.obs`). Give a file name
/// without folders to avoid this.
pub fn default_names(input: &str, version: u16) -> [Option<String>; 9] {
    let input = input.replace('*', "0");
    let stem = input
        .rsplit_once('.')
        .map_or(input.as_str(), |(stem, _)| stem);
    RINEX_FILES.map(|file| {
        let separate = matches!(file, RinexFile::Navigation(kind) if kind != NavFileKind::Mixed);
        (!separate || version <= SEPARATE_NAV_VERSION)
            .then(|| format!("{stem}.{}", file.extension()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expected names: those of the runs of RTKLIB-EX `convbin` with `-d` (section 27 of
    /// `testdata/reference/commands.txt`); the names of the files that those runs remove
    /// follow the output rule of RTKLIB-EX (source, read).
    #[test]
    fn default_names_follow_the_version() {
        let name = |text: &str| Some(text.to_owned());
        assert_eq!(
            default_names("a/log.ubx", 304),
            [
                name("a/log.obs"),
                name("a/log.nav"),
                None,
                None,
                None,
                None,
                None,
                None,
                name("a/log.sbs"),
            ]
        );
        assert_eq!(
            default_names("a/log.ubx", 211),
            [
                "obs", "nav", "gnav", "hnav", "qnav", "lnav", "cnav", "inav", "sbs"
            ]
            .map(|extension| Some(format!("a/log.{extension}")))
        );
        for (input, expected) in [
            ("a.b.ubx", "a.b.obs"),
            ("log", "log.obs"),
            ("a.b/log", "a.obs"),
            ("x*y.ubx", "x0y.obs"),
        ] {
            assert_eq!(default_names(input, 304)[0].as_deref(), Some(expected));
        }
    }
}
