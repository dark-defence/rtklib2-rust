//! Fuzz targets for the decoders and the file readers of `rtklib2-formats`.
//!
//! Each target is a function that takes the bytes of one fuzzer input and feeds
//! them to the decoders. It gives a count of the results of the decoders: the
//! unit tests check with it that each target reaches its decoder, and the fuzz
//! binaries drop it. Nothing is written to a file and no file is opened. A
//! panic, a hang or a very large allocation is the finding.
//!
//! | Target | Input form |
//! | --- | --- |
//! | `antex` | An antenna file, through the ANTEX reader and the NGS reader. |
//! | `convbin` | A UBX log, through both passes of the converter to RINEX, in memory. |
//! | `ntrip` | A request or an answer; after a 0 byte, the caster's mountpoint and login. |
//! | `options` | An option file (`.conf`) and the options that a run takes of it. |
//! | `pos` | A solution file (`.pos`) and its solutions; also a station, ERP and BLQ file. |
//! | `rtcm3_stream` | A byte stream, pushed in chunks into the RTCM 3 reader and decoder. |
//! | `rtcm3_messages` | Payloads packed into valid RTCM 3 frames (CRC passes). |
//! | `ubx_stream` | A byte stream, pushed in chunks into the UBX reader and decoders. |
//! | `ubx_messages` | Class, id and payload packed into valid UBX frames (checksum passes). |
//! | `rinex_obs` | A RINEX observation file. |
//! | `rinex_nav` | A RINEX navigation file. |
//! | `timetag` | The same bytes as a time-tag header and as one record (both position sizes). |
//!
//! The targets `convbin`, `rtcm3_messages`, `rtcm3_stream` and `ubx_stream`
//! take their options from control bytes after the mark [`CONTROL_MARK`] at the
//! start of the input ([`CONTROL_LEN`]). An input with no mark takes the
//! defaults, so a stored log is a good input as it is.
//!
//! The functions live in this library so that the replay test can call them on a
//! stable compiler without libFuzzer (build with `--no-default-features`). The
//! fuzz binaries in `fuzz_targets` only call one function each. To fuzz one
//! target on a nightly compiler with `cargo-fuzz`, in the root folder of the
//! repository:
//!
//! ```text
//! cargo +nightly fuzz run --fuzz-dir crates/rtklib2-fuzz -s none -a <target> \
//!     -- -max_len=65536
//! ```
//!
//! The lock file of this crate holds the versions of `rtklib2-core`,
//! `rtklib2-formats` and their dependencies. When one of them changes, a command
//! with `--locked` fails until this command, in the root folder of the
//! repository, updates the lock file:
//!
//! ```text
//! cargo update --manifest-path crates/rtklib2-fuzz/Cargo.toml \
//!     -p rtklib2-core -p rtklib2-formats
//! ```
//!
//! The CI job `fuzz` runs every target on a nightly compiler, only when
//! started by hand, on any branch, with `<n>` seconds per target (1 to 2400):
//!
//! ```text
//! gh workflow run CI --ref <branch> -f fuzz_seconds=<n>
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::io::Read;

use rtklib2_core::coord::{EcefPosition, EnuVector};
use rtklib2_core::earth::EarthOrientationTable;
use rtklib2_core::precise::{PreciseProducts, SatelliteAntenna};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::antex::{AntennaFile, read_antex, read_ngs, set_up_antenna};
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::convert::scan::scan;
use rtklib2_formats::convert::write::{RinexOutputs, write_rinex};
use rtklib2_formats::erp::read_erp;
use rtklib2_formats::ntrip::{Answer, CasterDecision};
use rtklib2_formats::options::{OptionSet, read_options};
use rtklib2_formats::pos::PosReader;
use rtklib2_formats::rinex::{NavFileKind, ObsStation};
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Options, Rtcm3Reader};
use rtklib2_formats::sp3::read_sp3;
use rtklib2_formats::station::find_station;
use rtklib2_formats::timetag::{self, PositionSize};
use rtklib2_formats::ubx::ack::{AckAck, AckNak};
use rtklib2_formats::ubx::cfg::ValGet;
use rtklib2_formats::ubx::decoder::UbxDecoder;
use rtklib2_formats::ubx::mon::{MonRf, MonVer};
use rtklib2_formats::ubx::nav::{NavDop, NavHpPosLlh, NavPvt};
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::nav_svin::NavSvin;
use rtklib2_formats::ubx::nav_time::{NavSol, NavTimeGps};
use rtklib2_formats::ubx::rawx::{CodeChoice, Rawx};
use rtklib2_formats::ubx::rxm_raw::RxmRaw;
use rtklib2_formats::ubx::rxm_sfrb::RxmSfrb;
use rtklib2_formats::ubx::sfrbx::Sfrbx;
use rtklib2_formats::ubx::tim::TimTm2;
use rtklib2_formats::ubx::{Frame, FrameReader, MAX_PAYLOAD, Message};
use rtklib2_formats::{ntrip, rinex};

/// Largest fuzzer input in bytes, a limit of this crate, not of libFuzzer. A
/// stored input in `testdata/fuzz` is at most this long, and the commands of
/// this crate give it to libFuzzer as `-max_len`, which cuts a longer input.
pub const MAX_INPUT_LEN: usize = 65536;

/// Mark at the start of an input of the targets `convbin`, `rtcm3_messages`,
/// `rtcm3_stream` and `ubx_stream` that holds control bytes. A stored log does
/// not start with it: RTCM 3 starts with 0xD3, UBX with 0xB5 0x62.
pub const CONTROL_MARK: [u8; 2] = *b"FZ";

/// Number of control bytes after [`CONTROL_MARK`]; the body follows them. An
/// input with no mark is all body. A control byte that the input does not hold
/// is 0. In order:
///
/// * byte 0: chunk size of `rtcm3_stream` and `ubx_stream`: the value modulo
///   64, plus 1;
/// * byte 1: flags, bit 0 the lowest. RTCM 3 targets (the options of RTKLIB-EX):
///   bit 0 `-EPHALL`, bit 1 `-GALINAV`, bit 2 `-GALFNAV`, bit 3 `-INVPRR`, bit 4
///   `-STA=` with bytes 2 and 3, bit 5 no start time, bit 6 one chosen code from
///   bytes 4 to 6. `convbin`: bit 0 RINEX 2.11 (else 3.04), bit 1 receiver
///   option `-MULTICODE`, bit 2 sorted satellites, bit 3 ionosphere in the
///   navigation header, bit 4 half-cycle correction (`-halfc`);
/// * bytes 2 and 3: the station id of `-STA=`, little endian;
/// * byte 4: the system of the chosen code, the value modulo 7: GPS, GLONASS,
///   Galileo, QZSS, SBAS, BeiDou, NavIC;
/// * byte 5: the band of the chosen code, `1` plus the value modulo 9;
/// * byte 6: the attribute of the chosen code, `A` plus the value modulo 26.
pub const CONTROL_LEN: usize = 7;

/// Place of the chunk size in the control bytes.
const CHUNK_BYTE: usize = 0;

/// Place of the flags in the control bytes.
const FLAG_BYTE: usize = 1;

/// Place of the station id (2 bytes) in the control bytes.
const STATION_BYTE: usize = 2;

/// Place of the system of the chosen code in the control bytes.
const SYSTEM_BYTE: usize = 4;

/// Place of the band of the chosen code in the control bytes.
const BAND_BYTE: usize = 5;

/// Place of the attribute of the chosen code in the control bytes.
const ATTRIBUTE_BYTE: usize = 6;

/// Number of band digits of a RINEX observation code, `1` to `9`.
const BANDS: u8 = 9;

/// Number of attribute letters of a RINEX observation code, `A` to `Z`.
const ATTRIBUTES: u8 = 26;

/// Flag of the RTCM 3 option `-EPHALL`.
const RTCM_ALL_EPHEMERIDES: u8 = 1;

/// Flag of the RTCM 3 option `-GALINAV`.
const RTCM_GALILEO_INAV: u8 = 1 << 1;

/// Flag of the RTCM 3 option `-GALFNAV`.
const RTCM_GALILEO_FNAV: u8 = 1 << 2;

/// Flag of the RTCM 3 option `-INVPRR`.
const RTCM_INVERT_RATE: u8 = 1 << 3;

/// Flag of the RTCM 3 option `-STA=`.
const RTCM_STATION: u8 = 1 << 4;

/// Flag of an RTCM 3 decoder with no start time.
const RTCM_NO_TIME: u8 = 1 << 5;

/// Flag of a chosen code of the RTCM 3 decoder.
const RTCM_CODE: u8 = 1 << 6;

/// Flag of RINEX 2.11 output of `convbin`.
const CONVBIN_RINEX_2: u8 = 1;

/// Flag of the receiver option `-MULTICODE` of `convbin`.
const CONVBIN_MULTICODE: u8 = 1 << 1;

/// Flag of sorted satellites of `convbin`.
const CONVBIN_SORT: u8 = 1 << 2;

/// Flag of the ionosphere in the navigation header of `convbin`.
const CONVBIN_IONOSPHERE: u8 = 1 << 3;

/// Flag of the half-cycle correction of `convbin`.
const CONVBIN_HALF_CYCLE: u8 = 1 << 4;

/// RINEX version of `convbin -v 2.11`.
const RINEX_2_VERSION: u16 = 211;

/// The receiver option of RTKLIB-EX that keeps every code of a band.
const MULTICODE_OPTION: &str = "-MULTICODE";

/// The navigation outputs of `convbin` with no output names: one of each kind.
/// Version 3 writes every record to `Mixed`; version 2 writes the records of each
/// system to its own kind.
const NAV_KINDS: [NavFileKind; 7] = [
    NavFileKind::Mixed,
    NavFileKind::Glonass,
    NavFileKind::Galileo,
    NavFileKind::Qzss,
    NavFileKind::BeiDou,
    NavFileKind::NavIc,
    NavFileKind::Sbas,
];

/// Name of the converter input in the header comment.
const CONVERTER_INPUT_NAME: &str = "fuzz input";

/// The systems of a chosen code, in the order of control byte 4.
const CODE_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
    System::Navic,
];

/// GPS week of `testdata/rtcm/GMSD7_20121014.rtcm3` (2012-10-14). The decoders
/// need a time to place the messages of a week or a day.
const RTCM_START_WEEK: i32 = 1710;

/// Chunk sizes of the stream targets are 1 to this number of bytes.
const CHUNK_SIZES: usize = 64;

/// A payload of a packed RTCM 3 frame is shorter than this number of bytes: the
/// frame header holds the payload length in 10 bits.
const RTCM_PAYLOAD_LIMIT: usize = 1024;

/// Number of UBX message types that the library decodes.
const UBX_TYPES: usize = 18;

/// Makes `UBX_ROWS` and `decode_types` from one list of the UBX types.
macro_rules! ubx_types {
    ($($kind:ty),* $(,)?) => {
        /// Class and id of each UBX type that the library decodes.
        const UBX_ROWS: [(u8, u8); UBX_TYPES] = [$((<$kind>::CLASS, <$kind>::ID)),*];

        /// Decodes `frame` as each type of `UBX_ROWS`. Gives the number of types
        /// that decoded it.
        fn decode_types(frame: &Frame) -> usize {
            [$(matches!(frame.decode::<$kind>(), Some(Ok(_)))),*]
                .into_iter()
                .filter(|ok| *ok)
                .count()
        }
    };
}

ubx_types!(
    AckAck,
    AckNak,
    ValGet,
    MonVer,
    MonRf,
    NavPvt,
    NavHpPosLlh,
    NavDop,
    NavSat,
    NavSig,
    Rawx,
    Sfrbx,
    RxmRaw,
    RxmSfrb,
    NavSol,
    NavTimeGps,
    TimTm2,
    NavSvin,
);

/// A harness function: takes the bytes of one fuzzer input and gives a count of
/// the results of its decoders (the doc of each target says which).
pub type Target = fn(&[u8]) -> usize;

/// Name and function of every target, sorted by name.
pub const TARGETS: [(&str, Target); 12] = [
    ("antex", antex),
    ("convbin", convbin),
    ("ntrip", ntrip),
    ("options", options),
    ("pos", pos),
    ("rinex_nav", rinex_nav),
    ("rinex_obs", rinex_obs),
    ("rtcm3_messages", rtcm3_messages),
    ("rtcm3_stream", rtcm3_stream),
    ("timetag", timetag),
    ("ubx_messages", ubx_messages),
    ("ubx_stream", ubx_stream),
];

/// An input split into its control bytes and its body (see [`CONTROL_LEN`]).
struct Control<'a> {
    body: &'a [u8],
    bytes: [u8; CONTROL_LEN],
}

impl<'a> Control<'a> {
    fn new(data: &'a [u8]) -> Control<'a> {
        let mut bytes = [0; CONTROL_LEN];
        let Some(rest) = data.strip_prefix(&CONTROL_MARK) else {
            return Control { body: data, bytes };
        };
        let (head, body) = rest.split_at(rest.len().min(CONTROL_LEN));
        bytes[..head.len()].copy_from_slice(head);
        Control { body, bytes }
    }

    /// Chunk size of the stream targets: 1 to `CHUNK_SIZES`.
    fn chunk(&self) -> usize {
        usize::from(self.bytes[CHUNK_BYTE]) % CHUNK_SIZES + 1
    }

    /// True when the flag byte has every bit of `flag`.
    fn has(&self, flag: u8) -> bool {
        self.bytes[FLAG_BYTE] & flag == flag
    }
}

/// Reads the bytes of an input one value at a time. A value that is cut by the
/// end of the input is `None`.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Cursor<'a> {
        Cursor { rest: data }
    }

    /// The next byte.
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(*first)
    }

    /// The next two bytes as a little endian number.
    fn u16_le(&mut self) -> Option<u16> {
        let low = self.byte()?;
        let high = self.byte()?;
        Some(u16::from_le_bytes([low, high]))
    }

    /// The next `n` bytes, or all that is left when fewer remain.
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, rest) = self.rest.split_at(n.min(self.rest.len()));
        self.rest = rest;
        head
    }
}

/// An RTCM 3 decoder with the options and the start time of the control bytes.
fn rtcm_decoder(control: &Control) -> Rtcm3Decoder {
    let mut options = Rtcm3Options::default();
    options.all_ephemerides = control.has(RTCM_ALL_EPHEMERIDES);
    options.galileo_inav_only = control.has(RTCM_GALILEO_INAV);
    options.galileo_fnav_only = control.has(RTCM_GALILEO_FNAV);
    options.invert_phase_range_rate = control.has(RTCM_INVERT_RATE);
    if control.has(RTCM_STATION) {
        let id = [control.bytes[STATION_BYTE], control.bytes[STATION_BYTE + 1]];
        options.station = Some(u16::from_le_bytes(id));
    }
    if control.has(RTCM_CODE) {
        let system = CODE_SYSTEMS[usize::from(control.bytes[SYSTEM_BYTE]) % CODE_SYSTEMS.len()];
        let band = char::from(b'1' + control.bytes[BAND_BYTE] % BANDS);
        let attribute = char::from(b'A' + control.bytes[ATTRIBUTE_BYTE] % ATTRIBUTES);
        if let Some(code) = Code::from_rinex(&format!("{band}{attribute}")) {
            options.codes.choose(system, code);
        }
    }
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_options(options);
    if !control.has(RTCM_NO_TIME)
        && let Ok(time) = Time::from_gps_week(RTCM_START_WEEK, 0.0)
    {
        decoder.set_time(time);
    }
    decoder
}

/// A converter input that is a byte slice.
struct SliceInput<'a>(&'a [u8]);

impl ConvertInput for SliceInput<'_> {
    fn name(&self) -> &str {
        CONVERTER_INPUT_NAME
    }

    fn open(&self) -> std::io::Result<Box<dyn Read + '_>> {
        Ok(Box::new(self.0))
    }
}

/// The UBX path of `convbin`: pass 1 and pass 2 of the converter, with the
/// observation output, one navigation output of each kind (`NAV_KINDS`) and the
/// SBAS log, all in memory. Options from the flags of the control bytes. Gives
/// the number of epochs, records and log lines that pass 2 wrote.
pub fn convbin(data: &[u8]) -> usize {
    let control = Control::new(data);
    let mut options = ConvertOptions::default();
    if control.has(CONVBIN_RINEX_2) {
        options.version = RINEX_2_VERSION;
    }
    if control.has(CONVBIN_MULTICODE) {
        options.receiver_options = MULTICODE_OPTION.to_string();
    }
    options.sort_satellites = control.has(CONVBIN_SORT);
    options.ionosphere = control.has(CONVBIN_IONOSPHERE);
    options.half_cycle = control.has(CONVBIN_HALF_CYCLE);
    let input = SliceInput(control.body);
    let inputs: [&dyn ConvertInput; 1] = [&input];
    let Ok(scanned) = scan(&inputs, InputFormat::Ubx, &options) else {
        return 0;
    };
    let (mut observation, mut log) = (Vec::new(), Vec::new());
    let mut navigation: [Vec<u8>; NAV_KINDS.len()] = Default::default();
    let mut outputs = RinexOutputs::new();
    outputs.observation = Some(&mut observation);
    for (kind, sink) in NAV_KINDS.into_iter().zip(navigation.iter_mut()) {
        outputs.navigation.push((kind, sink));
    }
    outputs.sbas_log = Some(&mut log);
    write_rinex(&inputs, &scanned, &mut outputs).map_or(0, |counts| {
        counts.observation + counts.navigation.iter().sum::<usize>() + counts.sbas_log
    })
}

/// Request and answer parsing of the NTRIP caster and client. The input is a
/// request or an answer. After its first 0 byte, where the caster text ends as
/// in RTKLIB-EX, come the mountpoint, the user and the password of the caster,
/// each ended by a 0 byte or by the end of the input; a missing one is empty.
/// The source table parsers get the body as lossy UTF-8 text, as the client
/// gives it. Gives 1 for an accepted request, plus the number of source table
/// rows.
pub fn ntrip(data: &[u8]) -> usize {
    let mut login = data
        .split(|byte| *byte == 0)
        .skip(1)
        .map(String::from_utf8_lossy);
    let mountpoint = login.next().unwrap_or_default();
    let user = login.next().unwrap_or_default();
    let password = login.next().unwrap_or_default();
    let decision = ntrip::caster_decision(data, &mountpoint, &user, &password);
    let _ = ntrip::client_answer(data, true);
    let header_len = match ntrip::client_answer(data, false) {
        Answer::SourceTable { header_len } | Answer::Stream { header_len } => header_len,
        _ => 0,
    };
    let _ = ntrip::server_answer(data);
    let body = ntrip::source_table_body(data.get(header_len..).unwrap_or_default());
    let _ = ntrip::source_table_complete(body);
    let text = String::from_utf8_lossy(body);
    let rows = ntrip::parse_source_table(&text).map_or(0, |rows| rows.len());
    let _ = ntrip::source_table_skipped(&text);
    usize::from(matches!(decision, CasterDecision::Accept { .. })) + rows
}

/// The names of the stations that are searched in the bytes of the target `pos`;
/// those of the stored station files, and an empty one.
const STATION_NAMES: [&str; 3] = ["3040", "STR200AUS", ""];

/// A date of the stored ERP files, for the value of a table (Modified Julian Date).
const ERP_TIME_MJD: f64 = 56228.75;

/// ERP reader, then the value of its table at a time.
fn earth_rotation(data: &[u8]) {
    let table = read_erp(data)
        .ok()
        .and_then(|records| EarthOrientationTable::try_new(records).ok());
    let time = Time::from_mjd(ERP_TIME_MJD);
    if let (Some(table), Ok(time)) = (table, time) {
        let _ = table.at(time);
    }
}

/// Solution file reader. Gives the number of records; each one is also turned into
/// the common solution. The bytes are also searched as a station position file and
/// a BLQ file, and read as an ERP file.
pub fn pos(data: &[u8]) -> usize {
    for name in STATION_NAMES {
        let _ = find_station(data, name);
        let _ = find_ocean_loading(data, name);
    }
    earth_rotation(data);
    let Ok(reader) = PosReader::new(data) else {
        return 0;
    };
    reader
        .filter_map(Result::ok)
        .inspect(|record| {
            let _ = record.to_solution();
        })
        .count()
}

/// ANTEX reader and NGS antenna file reader on the same bytes, then the search of
/// an antenna by the first and the last name that a reader found, also by the
/// name `*` of an observation header. Gives the number of antennas of the two
/// readers.
pub fn antex(data: &[u8]) -> usize {
    [read_antex(data), read_ngs(data)]
        .into_iter()
        .filter_map(Result::ok)
        .map(|file| search_antennas(&file))
        .sum()
}

/// Searches `file` as a run does. Gives the number of its receiver antennas and
/// satellite entries.
fn search_antennas(file: &AntennaFile) -> usize {
    for note in &file.notes {
        let _ = note.to_string();
    }
    let delta = EnuVector::from_raw([0.0; 3]);
    let ends = [file.antennas.first(), file.antennas.last()];
    for antenna in ends.into_iter().flatten() {
        let mut station = ObsStation::default();
        station.antenna_type.clone_from(&antenna.name);
        let _ = set_up_antenna(&antenna.name, delta, &station, file);
        let _ = set_up_antenna("*", delta, &station, file);
    }
    // The antennas of the first time that an entry names.
    let start = file.satellites.iter().find_map(|entry| entry.valid_from);
    if let Some(start) = start {
        let satellite = EcefPosition::try_new(26_560_000.0, 0.0, 0.0);
        let receiver = EcefPosition::try_new(6_378_137.0, 1_000_000.0, 0.0);
        if let (Ok(satellite), Ok(receiver)) = (satellite, receiver) {
            for (_, antenna) in file.satellite_antennas(start) {
                let _ = antenna.range_corrections(satellite, receiver);
            }
        }
    }
    file.antennas.len() + file.satellites.len()
}

/// Option file reader, then each way from the set to the options of a run that
/// the command `rnx2rtkp` takes. No file that the set names is opened. Gives the
/// number of keys with another value than the default, plus the number of values
/// that a run cannot do.
pub fn options(data: &[u8]) -> usize {
    let Ok((set, notes)) = read_options(data) else {
        return 0;
    };
    for note in &notes {
        let _ = note.to_string();
    }
    let refused = set.unsupported();
    for value in &refused {
        let _ = value.to_string();
    }
    let _ = set.post_options();
    let _ = set.spp_options();
    let _ = set.pos_options();
    let _ = set.writes_header();
    let _ = set.writes_option_lines();
    let _ = set.base_position();
    let _ = set.rover_position();
    let station = ObsStation::default();
    let (_, setups, _) = set.rtk_options_with_antennas(&station, &station, &AntennaFile::default());
    let _ = set.option_lines(None);
    let _ = set.option_lines(Some(&setups));
    let defaults = OptionSet::default();
    let changed = set.iter().zip(defaults.iter()).filter(|(a, b)| a != b);
    changed.count() + refused.len()
}

/// RTCM 3 reader and decoder on a byte stream, pushed in chunks. Options, start
/// time and chunk size from the control bytes. Gives the number of frames that
/// the decoder took with `Ok`.
pub fn rtcm3_stream(data: &[u8]) -> usize {
    let control = Control::new(data);
    let mut reader = Rtcm3Reader::new();
    let mut decoder = rtcm_decoder(&control);
    let mut results = 0;
    for piece in control.body.chunks(control.chunk()) {
        reader.push(piece);
        while let Some(frame) = reader.next_frame() {
            results += usize::from(decoder.decode_frame(&frame).is_ok());
        }
    }
    results
}

/// RTCM 3 message decoders on payloads that are packed into valid frames. Each
/// payload follows a 16 bit length (little endian; only its low 10 bits count).
/// Options and start time from the control bytes. Gives the number of frames that
/// the decoder took with `Ok`.
pub fn rtcm3_messages(data: &[u8]) -> usize {
    let control = Control::new(data);
    let mut cursor = Cursor::new(control.body);
    let mut decoder = rtcm_decoder(&control);
    let mut results = 0;
    while let Some(length) = cursor.u16_le() {
        let payload = cursor.take(usize::from(length) % RTCM_PAYLOAD_LIMIT);
        if let Ok(frame) = Rtcm3Frame::from_payload(payload) {
            results += usize::from(decoder.decode_frame(&frame).is_ok());
        }
    }
    results
}

/// The two UBX decoders: one for each choice of the RXM-RAWX code.
fn ubx_decoders() -> [UbxDecoder; 2] {
    [
        UbxDecoder::with_code_choice(CodeChoice::Multicode),
        UbxDecoder::with_code_choice(CodeChoice::Combined),
    ]
}

/// Feeds one frame to both UBX decoders and to the decoder of every message type.
/// Gives the number of types that decoded the frame plus the number of events
/// of the two decoders.
fn ubx_frame(decoders: &mut [UbxDecoder; 2], frame: &Frame) -> usize {
    let mut events = Vec::new();
    for decoder in decoders.iter_mut() {
        decoder.push_frame(frame, &mut events);
    }
    decode_types(frame) + events.len()
}

/// UBX reader and decoders on a byte stream, pushed in chunks. Chunk size from
/// the control bytes. Gives, summed over the frames, the number of message types
/// that decoded a frame plus the number of events of the two decoders.
pub fn ubx_stream(data: &[u8]) -> usize {
    let control = Control::new(data);
    let mut reader = FrameReader::new();
    let mut decoders = ubx_decoders();
    let mut results = 0;
    for piece in control.body.chunks(control.chunk()) {
        reader.push(piece);
        while let Some(frame) = reader.next_frame() {
            results += ubx_frame(&mut decoders, &frame);
        }
    }
    results
}

/// UBX decoders on frames with a valid checksum. A selector byte picks one of the
/// 18 known types (class and id from the list), or, for the other values, class
/// and id are the next two bytes. A 16 bit length (little endian) follows; it
/// counts modulo `MAX_PAYLOAD` plus 1, so each frame can be built. Gives, summed
/// over the frames, the number of message types that decoded a frame plus the
/// number of events of the two decoders.
pub fn ubx_messages(data: &[u8]) -> usize {
    let mut cursor = Cursor::new(data);
    let mut decoders = ubx_decoders();
    let mut results = 0;
    while let Some(selector) = cursor.byte() {
        let row = usize::from(selector) % (UBX_TYPES + 1);
        let (class, id) = match UBX_ROWS.get(row) {
            Some(&known) => known,
            None => {
                let (Some(class), Some(id)) = (cursor.byte(), cursor.byte()) else {
                    break;
                };
                (class, id)
            }
        };
        let Some(length) = cursor.u16_le() else {
            break;
        };
        let payload = cursor
            .take(usize::from(length) % (MAX_PAYLOAD + 1))
            .to_vec();
        if let Ok(frame) = Frame::new(class, id, payload) {
            results += ubx_frame(&mut decoders, &frame);
        }
    }
    results
}

/// RINEX observation file reader, also with a time span, a step and the engine
/// signals only, and the joining of what it reads. Gives 1 when the file is read.
pub fn rinex_obs(data: &[u8]) -> usize {
    let mut options = rinex::ObsReadOptions::default();
    options.start = Time::from_gps_week(1300, 0.0).ok();
    options.end = Time::from_gps_week(2500, 0.0).ok();
    options.interval = Some(30.0);
    options.engine_signals_only = true;
    if let Ok(obs) = rinex::read_obs_with(data, &options) {
        let joined = rinex::join_obs(vec![obs.clone(), obs]);
        debug_assert!(joined.marks.iter().all(|m| m.epoch <= joined.epochs.len()));
    }
    usize::from(rinex::read_obs(data).is_ok())
}

/// SP3 reader and RINEX clock reader, then the stores and the values at the first time
/// of each file. Gives the number of records of the two readers.
fn precise_files(data: &[u8]) -> usize {
    let mut products = PreciseProducts::default();
    let mut records = 0;
    let mut first = Vec::new();
    if let Ok(epochs) = read_sp3(data) {
        records += epochs.iter().map(|e| e.records.len()).sum::<usize>();
        let start = epochs
            .iter()
            .find_map(|e| e.records.first().map(|r| (r.satellite, e.time)));
        first.extend(start);
        let _ = products.orbits.add(epochs);
    }
    if let Ok(epochs) = rinex::read_clock(data) {
        records += epochs.iter().map(|e| e.records.len()).sum::<usize>();
        let start = epochs
            .iter()
            .find_map(|e| e.records.first().map(|r| (r.satellite, e.time)));
        first.extend(start);
        let _ = products.clocks.add(epochs);
    }
    let antenna = SatelliteAntenna::new([[1.0; 3]; 2]);
    for (satellite, time) in first {
        let _ = products.clock(satellite, time);
        let _ = products.state(satellite, time, Some(&antenna));
    }
    records
}

/// RINEX navigation file reader. Gives 1 when the file is read. The bytes are also read
/// as an SP3 file and a RINEX clock file.
pub fn rinex_nav(data: &[u8]) -> usize {
    precise_files(data);
    usize::from(rinex::read_nav(data).is_ok())
}

/// Time-tag file header and record decoders (both position sizes). Gives the
/// number of decoders that read the bytes.
pub fn timetag(data: &[u8]) -> usize {
    [
        timetag::decode_header(data).is_ok(),
        timetag::decode_record(data, PositionSize::Four).is_ok(),
        timetag::decode_record(data, PositionSize::Eight).is_ok(),
    ]
    .into_iter()
    .filter(|ok| *ok)
    .count()
}

#[cfg(test)]
mod tests;
