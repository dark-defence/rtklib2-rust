// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Options of the converter and the input that it reads.
//!
//! C: the structure `rnxopt_t` (`src/rtklib.h:1146-1189`) that `convbin` fills
//! (`cmdopts`, `app/consapp/convbin/convbin.c:425`) and that `convrnx` reads. [`ConvertOptions`]
//! holds the values that the scan of the input and the header need. The text parse of the
//! command line (`-ts`, `-te`, `-span`, `-hc` and the other `-h` options) is the work of
//! the program, not of this module.
//!
//! [`ConvertOptions::default`] gives the values that `convbin` has before it reads an
//! argument (`app/consapp/convbin/convbin.c:430-441`): RINEX 3.04, code and phase, all
//! seven systems, a time tolerance of 0.005 s, six frequencies and no mask.

use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::obstypes::{ObsKinds, SignalMask};

/// Format of the raw input. C: `format` of `convrnx`, `STRFMT_*` (`src/rtklib.h`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputFormat {
    /// u-blox UBX (`STRFMT_UBX`).
    Ubx,
}

/// One input of the converter: a name for the header comment and a source of bytes. A
/// program gives a file (the name is its path text); a test gives a slice.
///
/// C: an element of the list of the files that `expath` expands (`src/convrnx.c:1313`)
/// and the `fopen` of `open_strfile` (`src/convrnx.c:306-338`). The converter opens an
/// input once for each pass.
pub trait ConvertInput {
    /// The text that the header comment `log: ...` shows (C: the path of the file,
    /// `src/convrnx.c:363`).
    fn name(&self) -> &str;

    /// Opens the input from its start.
    ///
    /// # Errors
    ///
    /// The error of the source, for example a file that cannot be opened.
    fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>>;
}

/// The texts and numbers of the header that the options give, not the data. C: the fields
/// of `rnxopt_t` that `convbin` sets with `-hc`, `-hm`, `-hn`, `-ht`, `-ho`, `-hr`, `-ha`,
/// `-hp` and `-hd` (`app/consapp/convbin/convbin.c:477-523`).
///
/// The default has no text, no position and a zero antenna delta. The shapes follow
/// [`ObsHeader`](crate::rinex::ObsHeader), which cuts each text to the width of its field.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderFields {
    /// Comments (`comment`), first. Make them with [`add_comment`].
    pub comments: Vec<String>,
    /// Marker name (`marker`).
    pub marker_name: String,
    /// Marker number (`markerno`).
    pub marker_number: String,
    /// Marker type (`markertype`).
    pub marker_type: String,
    /// Observer (`name[0]`).
    pub observer: String,
    /// Agency (`name[1]`).
    pub agency: String,
    /// Receiver number, type and version (`rec`).
    pub receiver: [String; 3],
    /// Antenna number and type (`ant`).
    pub antenna: [String; 2],
    /// Approximate position, ECEF (m) (`apppos`). `None` lets the converter find it from
    /// the data (`setopt_apppos`, `src/convrnx.c:1243-1258`).
    pub approx_position: Option<[f64; 3]>,
    /// Antenna delta, height, east and north (m) (`antdel`).
    pub antenna_delta: [f64; 3],
}
