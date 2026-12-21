// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Options of the converter and the input that it reads.
//!
//! C: the structure `rnxopt_t` (`src/rtklib.h:1146-1189`) that `convbin` fills (`cmdopts`,
//! `app/consapp/convbin/convbin.c:425`) and that `convrnx` reads. [`ConvertOptions`] holds
//! the values that the scan of the input and the header need. The text parse of the command
//! line (`-ts`, `-te`, `-span`, `-hc` and the other `-h` options) is the work of the
//! program, not of this module.
//!
//! Fields of `rnxopt_t` that are not here: `outtime` and `outleaps` (`-ot`, `-ol`; set by
//! `convbin`, `app/consapp/convbin/convbin.c:536-541`, and read by the navigation header
//! writer of C: `out_time`, `src/rinex.c:2673`, and `out_leaps`, `src/rinex.c:2706`; the
//! writer of this crate, `write_nav_header`, writes no such line), `staid` (`-c`, the
//! names of the output files), the fields that `convbin` never sets (`tunit`, `autopos`,
//! `phshift`, `sep_nav`, `glo_cp_bias`), and the values that the scan gives (`tobs`,
//! `nobs`, `tstart`, `tend`: see [`crate::convert::scan`]).
//!
//! [`ConvertOptions::default`] gives the values that `convbin` has before it reads an
//! argument (`app/consapp/convbin/convbin.c:430-441`): RINEX 3.04, code and phase, all
//! seven systems, a time tolerance of 0.005 s, six frequencies and no mask.

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::obstypes::{ObsKinds, SignalMask};
use crate::Error;
use crate::error::{REASON_NOT_SUPPORTED, REASON_UNKNOWN_OPTION};
use crate::ubx::rawx::MULTICODE_OPTION;

/// Format of the raw input. C: `format` of `convrnx`, `STRFMT_*` (`src/rtklib.h`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputFormat {
    /// u-blox UBX (`STRFMT_UBX`).
    Ubx,
    /// RTCM 3 (`STRFMT_RTCM3`), with an explicit reference time for partial dates.
    Rtcm3,
}

/// The UBX receiver options of C that are words of their own, with the line of
/// `src/rcv/ublox.c` that reads each (`-INVCP` 351, `-RCVSTDS` 435 and 637, `-EPHALL`
/// 861, `-GALFNAV` 928, `-GALINAV` 998).
const UBX_WORDS_NOT_SUPPORTED: [&str; 5] =
    ["-INVCP", "-RCVSTDS", "-EPHALL", "-GALFNAV", "-GALINAV"];

/// The UBX receiver options of C that start a word and take a value, with the line of
/// `src/rcv/ublox.c` that reads each (`-TADJ=` 316 and 415, `-MAX_STD_CP=` 424,
/// `-STD_SLIP=` 429, `-TRKM_ADJ=` 608).
const UBX_PREFIXES_NOT_SUPPORTED: [&str; 4] =
    ["-TADJ=", "-MAX_STD_CP=", "-STD_SLIP=", "-TRKM_ADJ="];

impl InputFormat {
    /// Checks the text of the receiver options (`-ro` of `convbin`) against the options
    /// that the converter accepts for this format.
    ///
    /// KD-CS4: for UBX the text is read word by word (ASCII blanks). `-MULTICODE` is the
    /// only word accepted here. Public UBX [all ephemerides][all] setting does not enable
    /// `-EPHALL` here. Other words of C UBX decoder (`-TADJ=`, `-INVCP`, `-MAX_STD_CP=`,
    /// `-STD_SLIP=`, `-RCVSTDS`, `-TRKM_ADJ=` as prefixes or words, `-EPHALL`,
    /// `-GALFNAV`, `-GALINAV`; `src/rcv/ublox.c` lines 316, 351, 415, 424,
    /// 429, 435, 608, 637, 861, 928, 998) give [`Error::ReceiverOption`] with the
    /// reason `not supported`. Any other word, also an option of another decoder and two
    /// options with no blank between them, gives the reason `unknown option`. C finds each
    /// option with `strstr` anywhere in the text and ignores the rest (line 433 and the
    /// lines above). C keeps the text in a buffer of 256 bytes (`src/rtklib.h:1172`, 1273)
    /// and copies it with no length check (`app/consapp/convbin/convbin.c:472`,
    /// `src/convrnx.c:202`, 1378), so a text of 256 bytes or more has no defined result in
    /// C; this function reads a text of any length. Every shorter text that it accepts
    /// gives the result of C.
    ///
    /// ```
    /// use rtklib2_formats::convert::options::InputFormat;
    ///
    /// assert!(InputFormat::Ubx.check_receiver_options("-MULTICODE").is_ok());
    /// assert!(InputFormat::Ubx.check_receiver_options("-EPHALL").is_err());
    /// ```
    ///
    /// [all]: crate::ubx::decoder::UbxDecoder::set_all_ephemerides
    ///
    /// # Errors
    ///
    /// [`Error::ReceiverOption`] for the first word that the decoder does not take.
    pub fn check_receiver_options(self, text: &str) -> Result<(), Error> {
        match self {
            InputFormat::Rtcm3 => crate::rtcm3::Rtcm3Options::from_options(text).map(|_| ()),
            InputFormat::Ubx => {
                for word in text.split_ascii_whitespace() {
                    let reason = if word == MULTICODE_OPTION {
                        continue;
                    } else if UBX_WORDS_NOT_SUPPORTED.contains(&word)
                        || UBX_PREFIXES_NOT_SUPPORTED
                            .iter()
                            .any(|prefix| word.starts_with(prefix))
                    {
                        REASON_NOT_SUPPORTED
                    } else {
                        REASON_UNKNOWN_OPTION
                    };
                    return Err(Error::ReceiverOption {
                        word: word.to_owned(),
                        reason,
                    });
                }
                Ok(())
            }
        }
    }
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
///
/// An ECEF vector cannot replace the approximate position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::coord::EcefVector;
/// use rtklib2_formats::convert::options::HeaderFields;
/// fn replace(fields: &mut HeaderFields, vector: EcefVector) {
///     fields.approx_position = Some(vector);
/// }
/// ```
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
    /// Antenna number, type and setup text (`ant`). Only first two are printed;
    /// any nonempty piece blocks the station antenna group.
    pub antenna: [String; 3],
    /// Approximate position, ECEF (m) (`apppos`). `None` lets the converter find it from
    /// the data (`setopt_apppos`, `src/convrnx.c:1243-1258`).
    pub approx_position: Option<EcefPosition>,
    /// Antenna delta, height, east and north (m) (`antdel`).
    pub antenna_delta: [f64; 3],
}

/// The options of the converter. See the module documentation.
///
/// Build it with [`ConvertOptions::default`] and set the fields by assignment.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ConvertOptions {
    /// RINEX version number, 210 to 212 or 300 to 305 (`rnxver`).
    pub version: u16,
    /// Systems to convert (`navsys`). The scan limits them by the version first
    /// (`convrnx`, `src/convrnx.c:1479-1484`).
    pub systems: Vec<System>,
    /// Satellites that are not written (`exsats`).
    pub excluded: Vec<Satellite>,
    /// Whether pass 2 sorts the satellites of each epoch by satellite number (`sortsats`,
    /// option `-sortsats`; `src/convrnx.c:1083-1085`); pass 1 sorts the same epochs before
    /// the approximate position. The default is `false`: the order of the receiver.
    pub sort_satellites: bool,
    /// Whether the half-cycle correction is on (`halfcyc`, option `-halfc`). Pass 1 lists
    /// the spans of the half-cycle bit and how the receiver resolved them (`scan_file`,
    /// `src/convrnx.c:805-808`) and pass 2 corrects the epochs of the resolved ones
    /// (`convobs`, `src/convrnx.c:1078-1081`). A signal with no phase keeps no phase:
    /// known difference KD-CW4 of [`crate::convert::write`]. The default is `false`.
    pub half_cycle: bool,
    /// Start time in GPST (`ts`). `None` keeps all from the start of the input.
    pub start: Option<Time>,
    /// End time in GPST (`te`). `None` keeps all up to the end of the input.
    pub end: Option<Time>,
    /// RTCM 3 reference time in GPST (`trtcm`, `-tr`). It does not screen epochs.
    /// The library uses this, then `start`, then `end`; no file metadata or clock.
    pub rtcm_time: Option<Time>,
    /// Interval of the epochs to write (s) (`tint`); `None` or 0 keeps all.
    pub interval: Option<f64>,
    /// Tolerance of the time tests (s) (`ttol`). 0 or less gives the default 0.025 s in
    /// the epoch screen only (`screent_ttol`, `src/convrnx.c:1025`).
    pub tolerance: f64,
    /// Number of the frequencies (`-f`, `nf`), 1 to 7. The scan limits it to 2 for
    /// version 2.10 and below (`src/convrnx.c:1487`).
    pub frequencies: u8,
    /// Signal mask (`mask`).
    pub mask: SignalMask,
    /// Kinds of the observation types to write (`obstype`).
    pub kinds: ObsKinds,
    /// Whether the navigation header holds the ionosphere (`outiono`, option `-oi`).
    pub ionosphere: bool,
    /// Receiver options (`rcvopt`, option `-ro`), for example `-MULTICODE`.
    pub receiver_options: String,
    /// GLONASS channels given by the user, as slot number and channel (`glofcn`, option
    /// `--glofcn`).
    pub glonass_channels: Vec<(u8, i32)>,
    /// Header texts and numbers.
    pub header: HeaderFields,
    /// Program name of the header (`prog`).
    pub program: String,
    /// Run by of the header (`runby`).
    pub run_by: String,
    /// Date text of the header (`date`); [`run_date_text`](crate::rinex::run_date_text)
    /// gives the C text.
    pub date: String,
}

impl Default for ConvertOptions {
    fn default() -> ConvertOptions {
        ConvertOptions {
            version: DEFAULT_VERSION,
            systems: vec![
                System::Gps,
                System::Glonass,
                System::Galileo,
                System::Qzss,
                System::Sbas,
                System::BeiDou,
                System::Navic,
            ],
            excluded: Vec::new(),
            sort_satellites: false,
            half_cycle: false,
            start: None,
            end: None,
            rtcm_time: None,
            interval: None,
            tolerance: DEFAULT_TOLERANCE_S,
            frequencies: DEFAULT_FREQUENCIES,
            mask: SignalMask::new(),
            kinds: ObsKinds::new(true, true, false, false),
            ionosphere: false,
            receiver_options: String::new(),
            glonass_channels: Vec::new(),
            header: HeaderFields::default(),
            program: String::new(),
            run_by: String::new(),
            date: String::new(),
        }
    }
}

/// RINEX version of `convbin` without `-v` (`opt->rnxver=304`,
/// `app/consapp/convbin/convbin.c:433`).
const DEFAULT_VERSION: u16 = 304;

/// Time tolerance of `convbin` (`opt->ttol=0.005`, `app/consapp/convbin/convbin.c:436`).
const DEFAULT_TOLERANCE_S: f64 = 0.005;

/// Number of frequencies of `convbin` without `-f` (`nf=6`,
/// `app/consapp/convbin/convbin.c:430`).
const DEFAULT_FREQUENCIES: u8 = 6;

/// Most comments of a header (`MAXCOMMENT`, `src/rtklib.h:282`).
const MAX_COMMENTS: usize = 100;

/// Most bytes of the text of one call: the buffer holds 256 bytes with the end byte
/// (`buff[256]`, `src/rinex.c:1714`).
const MAX_COMMENT_BYTES: usize = 255;

/// Bytes of the first line of a comment (`60-indent`, `src/rinex.c:1738`).
const COMMENT_LINE_BYTES: usize = 60;

/// Blanks at the start of each line after the first (`indent`, `src/rinex.c:1737`).
const CONTINUATION_INDENT: usize = 2;

/// Adds a comment text to the list of comments. C: `rnxcomment`, `src/rinex.c:1713-1746`.
///
/// * The text is cut to 255 bytes; the rest is lost (C still returns 1).
/// * An empty text adds nothing (`src/rinex.c:1727-1728`).
/// * The first line goes to the first empty comment, or to the end of the list. It holds
///   at most 60 bytes. The rest goes to the next comments, each with 2 blanks and at most
///   58 bytes of text (C `strcpy` of 4 blanks, then `memcpy` at offset 2,
///   `src/rinex.c:1739-1741`). As in C, a next comment is overwritten even when it is not
///   empty.
/// * The list holds at most 100 comments. When the text needs a place beyond that, the
///   function returns `false` and the rest of the text is lost.
///
/// C takes the text as a `printf` format (`src/rinex.c:1717`), and `convbin` passes the
/// text of `-hc` as that format (`app/consapp/convbin/convbin.c:478`); here the text is
/// taken as it is.
///
/// KD-CS3: a cut that would split a character moves back to the start of that character,
/// so the line is shorter than C writes it (C cuts the bytes, which a `String` cannot
/// hold). For ASCII text, the text of a RINEX header, the lines are those of C.
///
/// ```
/// use rtklib2_formats::convert::options::add_comment;
///
/// let mut comments = Vec::new();
/// assert!(add_comment(&mut comments, "format: u-blox UBX"));
/// assert_eq!(comments, ["format: u-blox UBX"]);
/// ```
pub fn add_comment(comments: &mut Vec<String>, text: &str) -> bool {
    let mut rest = prefix(text, MAX_COMMENT_BYTES);
    let mut slot = comments
        .iter()
        .position(String::is_empty)
        .unwrap_or(comments.len());
    let mut indent = 0;
    while !rest.is_empty() {
        if slot >= MAX_COMMENTS {
            return false;
        }
        let line = prefix(rest, COMMENT_LINE_BYTES - indent);
        let comment = format!("{}{line}", " ".repeat(indent));
        match comments.get_mut(slot) {
            Some(place) => *place = comment,
            None => comments.push(comment),
        }
        rest = &rest[line.len()..];
        slot += 1;
        indent = CONTINUATION_INDENT;
    }
    true
}

/// The longest start of `text` that has at most `bytes` bytes and ends at the end of a
/// character.
fn prefix(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text of `length` bytes: the digit of each position modulo 10.
    fn digits(length: usize) -> String {
        (0..length)
            .map(|i| char::from(b'0' + (i % 10) as u8))
            .collect()
    }

    /// The word and reason of a receiver option error.
    fn option_error(text: &str) -> Option<(String, &'static str)> {
        match InputFormat::Ubx.check_receiver_options(text) {
            Err(Error::ReceiverOption { word, reason }) => Some((word, reason)),
            Err(other) => panic!("another error: {other}"),
            Ok(()) => None,
        }
    }

    /// Words of the C UBX decoder (`src/rcv/ublox.c` lines 316 to 998) and words that C
    /// would not find with `strstr`.
    #[test]
    fn receiver_options_of_ubx() {
        for text in ["", "  ", "-MULTICODE", " -MULTICODE	"] {
            assert_eq!(option_error(text), None, "{text:?}");
        }
        for text in ["-EPHALL", "-TADJ=0.1", "-INVCP"] {
            let (word, reason) = option_error(text).unwrap();
            assert_eq!((word.as_str(), reason), (text, "not supported"));
        }
        for text in ["-MULTICODEX", "-MULTICODE-EPHALL", "-STA=1"] {
            let (word, reason) = option_error(text).unwrap();
            assert_eq!((word.as_str(), reason), (text, "unknown option"));
        }
        // The first bad word is the one named.
        assert_eq!(
            option_error("-MULTICODE -INVCP"),
            Some(("-INVCP".to_string(), "not supported"))
        );
    }

    // Expected values below are worked by hand from `rnxcomment` (`src/rinex.c:1713-1746`).

    #[test]
    fn an_empty_text_adds_nothing_and_succeeds() {
        let mut comments = vec!["a".to_string()];
        assert!(add_comment(&mut comments, ""));
        assert_eq!(comments, ["a"]);
        // Also when the list is full (`req==0` returns before the search, line 1727).
        let mut full = vec!["x".to_string(); MAX_COMMENTS];
        assert!(add_comment(&mut full, ""));
        assert_eq!(full.len(), MAX_COMMENTS);
    }

    #[test]
    fn a_text_of_60_bytes_is_one_comment_and_61_bytes_are_two() {
        let mut comments = Vec::new();
        assert!(add_comment(&mut comments, &digits(60)));
        assert_eq!(comments, [digits(60)]);
        // 61 bytes: 60 in the first, then 2 blanks and the 61st byte (position 60: "0").
        let mut comments = Vec::new();
        assert!(add_comment(&mut comments, &digits(61)));
        assert_eq!(comments, [digits(60), "  0".to_string()]);
    }

    #[test]
    fn next_lines_start_with_two_blanks_and_hold_58_bytes() {
        // 150 bytes = 60 + 58 + 32. Line 2 holds the bytes 60 to 117, line 3 the bytes 118
        // to 149.
        let text = digits(150);
        let mut comments = Vec::new();
        assert!(add_comment(&mut comments, &text));
        assert_eq!(comments.len(), 3);
        assert_eq!(comments[0], &text[..60]);
        assert_eq!(comments[1], format!("  {}", &text[60..118]));
        assert_eq!(comments[2], format!("  {}", &text[118..]));
    }

    #[test]
    fn a_text_is_cut_to_255_bytes() {
        // 255 = 60 + 58 + 58 + 58 + 21: five comments, the last with 2 blanks and 21 bytes.
        let text = digits(300);
        let mut comments = Vec::new();
        assert!(add_comment(&mut comments, &text));
        assert_eq!(comments.len(), 5);
        assert_eq!(comments[4], format!("  {}", &text[234..255]));
    }

    #[test]
    fn the_text_goes_to_the_first_empty_comment_and_overwrites_the_next_ones() {
        let mut comments = vec!["a".to_string(), String::new(), "c".to_string()];
        assert!(add_comment(&mut comments, "b"));
        assert_eq!(comments, ["a", "b", "c"]);
        // The first empty comment is taken again; a second line overwrites "c".
        let mut comments = vec!["a".to_string(), String::new(), "c".to_string()];
        let text = digits(70);
        assert!(add_comment(&mut comments, &text));
        assert_eq!(comments[0], "a");
        assert_eq!(comments[1], &text[..60]);
        assert_eq!(comments[2], format!("  {}", &text[60..]));
        assert_eq!(comments.len(), 3);
    }

    #[test]
    fn no_place_beyond_100_comments() {
        // 99 comments: the first line takes the last place (index 99), the second line has
        // none (`i>=MAXCOMMENT` returns 0, line 1736).
        let mut comments = vec!["x".to_string(); MAX_COMMENTS - 1];
        assert!(!add_comment(&mut comments, &digits(70)));
        assert_eq!(comments.len(), MAX_COMMENTS);
        assert_eq!(comments[MAX_COMMENTS - 1], digits(60));
        // 100 comments: no place for the first line.
        let mut full = vec!["x".to_string(); MAX_COMMENTS];
        assert!(!add_comment(&mut full, "y"));
        assert!(full.iter().all(|comment| comment == "x"));
        // A text that fits the last place gives true.
        let mut comments = vec!["x".to_string(); MAX_COMMENTS - 1];
        assert!(add_comment(&mut comments, &digits(60)));
    }

    #[test]
    fn a_cut_inside_a_character_moves_back() {
        // "a" and 30 two-byte characters are 61 bytes. The 30th character holds the bytes
        // 59 and 60, so the cut at 60 bytes would split it: the first comment keeps 29.
        let text = format!("a{}", "\u{e9}".repeat(30));
        let mut comments = Vec::new();
        assert!(add_comment(&mut comments, &text));
        assert_eq!(
            comments,
            [format!("a{}", "\u{e9}".repeat(29)), "  \u{e9}".to_string()]
        );
    }
}
