//! Shared source adapters of RTCM encoder checks. No expected frame supplies input.

use crate::common;
use rtklib2_core::obs::{CodeSelection, ObsEpoch};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::{Code, CodeOptions};
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
use rtklib2_formats::rtcm3::{Rtcm3Encoder, Rtcm3Frame, Rtcm3Reader};
use rtklib2_formats::ubx::decoder::UbxDecoder;
use std::collections::{BTreeMap, BTreeSet};

pub const STR1: &str = "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx";
pub const STR1_NAV: &str = "rinex/STR100AUS_R_20263000000_01D_MN.rnx";
/// Reference build: four primary plus three extra slots (`src/rtklib.h:158-164`).
const EXTRA: usize = 3;
const LABEL_COLUMN: usize = 60;
const VALUE_WIDTH: usize = 16;
const SATELLITE_WIDTH: usize = 3;
const LLI_COLUMN: usize = 14;

pub fn ubx_epochs() -> Vec<ObsEpoch> {
    let mut decoder = UbxDecoder::new();
    let mut events = Vec::new();
    decoder.push_bytes(&common::read_bytes("raw/ubx_20080526.ubx"), &mut events);
    events
        .into_iter()
        .filter_map(|event| match event {
            RawEvent::Epoch(epoch) => Some(epoch),
            _ => None,
        })
        .collect()
}

/// Header code order only; values use existing RINEX reader below. Source 3.04 has
/// constant lists, without flag-4 changes. No RINEX 2 projection.
fn header_types(text: &str) -> BTreeMap<System, Vec<String>> {
    let mut types = BTreeMap::new();
    let mut current = None;
    for line in text
        .lines()
        .take_while(|line| !line.contains("END OF HEADER"))
    {
        if !line
            .get(LABEL_COLUMN..)
            .is_some_and(|label| label.starts_with("SYS / # / OBS TYPES"))
        {
            continue;
        }
        if let Some(system) = line.chars().next().and_then(System::from_letter) {
            current = Some(system);
        }
        let system = current.expect("MS source type continuation");
        types
            .entry(system)
            .or_insert_with(Vec::new)
            .extend(line[6..LABEL_COLUMN].split_whitespace().map(str::to_owned));
    }
    types
}

/// C `set_index` (`src/rinex.c:990-1048`): priority first, first tie, then extra codes
/// in header order. Uses core code tables, not encoder tables or expected MSM bytes.
fn source_slots(system: System, types: &[String], options: &CodeOptions) -> BTreeMap<Code, usize> {
    let codes: Vec<_> = types
        .iter()
        .filter_map(|name| Code::from_rinex(&name[1..]))
        .collect();
    let mut slots = BTreeMap::new();
    for slot in 0..CodeSelection::FREQUENCY_INDEXES {
        let mut best = None;
        let mut priority = 0;
        for &code in &codes {
            let rank = code.priority_with(system, options).unwrap_or(0);
            if code.frequency_index(system) == Some(slot) && rank > priority {
                best = Some(code);
                priority = rank;
            }
        }
        if let Some(code) = best {
            slots.insert(code, slot);
        }
    }
    for slot in CodeSelection::FREQUENCY_INDEXES..CodeSelection::FREQUENCY_INDEXES + EXTRA {
        let next = codes.iter().find(|code| {
            !slots.contains_key(code) && code.priority_with(system, options).unwrap_or(0) > 0
        });
        if let Some(&code) = next {
            slots.insert(code, slot);
        } else {
            break;
        }
    }
    slots
}

#[derive(Default)]
struct SourceFlags {
    coded: BTreeSet<Code>,
    phase: BTreeSet<Code>,
}

/// Blank pseudorange with field LLI still sets C code (`src/rinex.c:914-921`).
/// Reads C/L flag bytes only; existing RINEX reader owns every numeric value.
fn source_flags(
    text: &str,
    types: &BTreeMap<System, Vec<String>>,
) -> Vec<BTreeMap<Satellite, SourceFlags>> {
    let mut epochs: Vec<BTreeMap<Satellite, SourceFlags>> = Vec::new();
    for line in text
        .lines()
        .skip_while(|line| !line.contains("END OF HEADER"))
        .skip(1)
    {
        if line.starts_with('>') {
            epochs.push(BTreeMap::new());
            continue;
        }
        let Some(sat) = line
            .get(..SATELLITE_WIDTH)
            .and_then(|id| id.parse::<Satellite>().ok())
        else {
            continue;
        };
        let Some(types) = types.get(&sat.system()) else {
            continue;
        };
        for (i, name) in types
            .iter()
            .enumerate()
            .filter(|(_, name)| name.starts_with(['C', 'L']))
        {
            if line
                .as_bytes()
                .get(SATELLITE_WIDTH + i * VALUE_WIDTH + LLI_COLUMN)
                .is_some_and(|&lli| lli.is_ascii_digit() && (lli - b'0') & 3 != 0)
            {
                let flags = epochs
                    .last_mut()
                    .expect("MS source epoch")
                    .entry(sat)
                    .or_default();
                let code = Code::from_rinex(&name[1..]).expect("MS source code");
                if name.starts_with('C') {
                    flags.coded.insert(code);
                } else {
                    flags.phase.insert(code);
                }
            }
        }
    }
    epochs
}

/// C `readrnxobs`/`decode_obsdata`, then `sortobs` and epoch grouping in `rnx2rtcm`.
/// Keeps raw records. Only final C-coded source slots get provenance.
pub fn rinex_epochs(relative: &str) -> Vec<ObsEpoch> {
    rinex_epochs_with_options(relative, &CodeOptions::default())
}

/// Source projection with explicit C code priorities; default path stays unchanged.
pub fn rinex_epochs_with_options(relative: &str, options: &CodeOptions) -> Vec<ObsEpoch> {
    let text = std::fs::read_to_string(common::testdata(relative)).expect("MS source RINEX");
    let types = header_types(&text);
    let flags = source_flags(&text, &types);
    let slots: BTreeMap<_, _> = types
        .iter()
        .map(|(&system, types)| (system, source_slots(system, types, options)))
        .collect();
    let mut source = read_obs_file(common::testdata(relative)).expect("MS source RINEX values");
    assert_eq!(source.version, 3.04, "MS projection is RINEX 3.04");
    assert_eq!(source.epochs.len(), flags.len(), "MS source epoch flags");
    for (epoch, flags) in source.epochs.iter_mut().zip(flags) {
        epoch.satellites.sort_by_key(|record| record.satellite);
        for record in &mut epoch.satellites {
            for signal in &mut record.signals {
                let coded = signal.pseudorange.is_some_and(|p| p != 0.0)
                    || flags
                        .get(&record.satellite)
                        .is_some_and(|flags| flags.coded.contains(&signal.code));
                signal.source_slot = coded
                    .then(|| slots[&record.satellite.system()].get(&signal.code).copied())
                    .flatten();
                signal.doppler = signal.doppler.map(|d| f64::from(d as f32));
                signal.snr = signal.snr.map(|s| f64::from(s as f32));
                signal.lli &= 3;
            }
            if *options != CodeOptions::default()
                && !record.signals.is_empty()
                && record
                    .signals
                    .iter()
                    .all(|signal| signal.source_slot.is_none())
            {
                let allowed = &slots[&record.satellite.system()];
                assert!(
                    record
                        .signals
                        .iter()
                        .filter(|signal| allowed.contains_key(&signal.code))
                        .all(|signal| {
                            [signal.pseudorange, signal.phase, signal.doppler, signal.snr]
                                .into_iter()
                                .all(|v| v.is_none_or(|v| v == 0.0))
                                && signal.lli == 0
                        }),
                    "MS override empty C slots lose no eligible value"
                );
                assert!(
                    flags.get(&record.satellite).is_none_or(|flags| {
                        flags
                            .coded
                            .iter()
                            .chain(&flags.phase)
                            .all(|code| !allowed.contains_key(code))
                    }),
                    "MS override empty C slots lose no eligible LLI"
                );
                // C keeps satellite after rejecting all slot positions. Derived option
                // input omits rejected raw signals (`src/rinex.c:842-850,914-931`).
                record.signals.clear();
            }
        }
    }
    source.epochs
}

/// Last retained GLONASS ephemeris in C tof/toe/satellite order wins
/// (`src/rtkcmn.c:3008-3033`, `util/rnx2rtcm/rnx2rtcm.c:219-227`).
pub fn str1_glonass_ephemerides() -> Vec<rtklib2_core::ephemeris::GlonassEphemeris> {
    let nav = read_nav_file(common::testdata(STR1_NAV)).expect("MS source navigation");
    let mut glonass = nav.glonass_ephemerides().to_vec();
    assert_eq!(glonass.len(), 450, "MS source GLONASS records");
    glonass.sort_by_key(|ephemeris| {
        (
            ephemeris.tof.secs(),
            ephemeris.toe.secs(),
            ephemeris.satellite,
        )
    });
    glonass
}

pub fn seed_str1_channels(encoder: &mut Rtcm3Encoder) {
    for ephemeris in str1_glonass_ephemerides() {
        encoder.set_glonass_ephemeris(ephemeris);
    }
}

/// Original STR1 fields and raw source blanks define exact replacements. C signal
/// IDs from `src/rtcm3.c:83-119`; stored values from "MSM encoder reference runs".
/// Epoch ranges are inclusive, zero based, 30 s apart. No output selects this set.
pub fn check_str1_frame(
    actual: &Rtcm3Frame,
    original: &Rtcm3Frame,
    index: usize,
    epoch: &ObsEpoch,
    message: &str,
) -> usize {
    let kind = original.number() % 10;
    let cases = [
        (2..=3, "R02", "2C", 8, -277011, -1108045),
        (6..=6, "R02", "2C", 8, -44874, -179496),
        (8..=23, "R02", "2C", 8, -44874, -179496),
        (18..=18, "G31", "1C", 2, 154032, 616129),
        (18..=18, "G31", "2W", 10, -27989, -111957),
        (20..=37, "G31", "1C", 2, -194585, -778340),
        (21..=21, "R02", "1C", 2, -245657, -982627),
        (21..=21, "R02", "1P", 3, -249684, -998736),
        (23..=23, "R02", "1C", 2, -43292, -173168),
        (23..=23, "R02", "1P", 3, -47319, -189277),
        (63..=70, "C02", "6I", 8, -210767, -843067),
        (72..=81, "C02", "6I", 8, 224733, 898932),
        (95..=119, "C02", "6I", 8, -423, -1693),
        (100..=119, "C12", "2I", 2, 3783, 15132),
        (116..=116, "C02", "2I", 2, 213910, 855638),
    ];
    let system = match original.number() / 10 {
        107 => System::Gps,
        108 => System::Glonass,
        109 => System::Galileo,
        111 => System::Qzss,
        112 => System::BeiDou,
        _ => panic!("MR supported STR1 system"),
    };
    let mut expected = fields(original);
    let mut changed = Vec::new();
    for (range, name, code, id, compact, extended) in cases {
        if kind == 1 || !range.contains(&index) {
            continue;
        }
        let satellite: rtklib2_core::sat::Satellite = name.parse().unwrap();
        let key = (satellite.prn(), id);
        if satellite.system() != system || !expected.cells.contains_key(&key) {
            continue;
        }
        let record = epoch
            .satellites
            .iter()
            .find(|record| record.satellite == satellite)
            .unwrap();
        let signal = record
            .signals
            .iter()
            .find(|signal| signal.code == Code::from_rinex(code).unwrap())
            .unwrap();
        assert_eq!(
            record.source_signal(signal.source_slot.unwrap()),
            Some(signal),
            "MR final eligible source slot {index} {name} {code}"
        );
        assert!(
            signal.phase.is_none(),
            "MR original source L blank {index} {name} {code}"
        );
        assert_eq!(
            expected.cells[&key][1],
            Some(if kind <= 5 { compact } else { extended }),
            "MR exact stored C field {index} {name} {code}"
        );
        expected.cells.get_mut(&key).unwrap()[1] =
            Some(if kind <= 5 { -(1 << 21) } else { -(1 << 23) });
        changed.push(key);
    }
    if changed.is_empty() {
        assert_eq!(actual.to_bytes(), original.to_bytes(), "{message}");
    } else {
        assert_eq!(
            field_bytes(&fields(original)),
            original.to_bytes(),
            "MR original field serialization lossless"
        );
        let actual_fields = fields(actual);
        for key in &changed {
            assert_eq!(
                actual_fields.cells[key][1], expected.cells[key][1],
                "{message}; missing source phase {key:?}"
            );
        }
        assert_eq!(
            actual.to_bytes(),
            field_bytes(&expected),
            "{message}; only named phase fields and CRC change"
        );
    }
    changed.len()
}

/// Independent wire fields, C array order (`src/rtcm3e.c:2189-2617`). Values stay raw
/// integers; no encoder conversion, decoder selection or phase tolerance enters checks.
#[derive(Debug, Clone)]
pub struct MsmFields {
    pub number: u16,
    pub station: u32,
    pub time: u32,
    pub sync: bool,
    pub issue: u32,
    pub flags: u32,
    pub satellites: BTreeMap<u8, Vec<Option<i32>>>,
    pub signals: Vec<u8>,
    pub cells: BTreeMap<(u8, u8), Vec<Option<i32>>>,
}

/// C MSM layouts: P, phase, lock, half, CNR, fine rate (`src/rtcm3e.c:2435-2617`).
const CELL_WIDTHS: [[usize; 6]; 7] = [
    [15, 0, 0, 0, 0, 0],
    [0, 22, 4, 1, 0, 0],
    [15, 22, 4, 1, 0, 0],
    [15, 22, 4, 1, 6, 0],
    [15, 22, 4, 1, 6, 15],
    [20, 24, 10, 1, 10, 0],
    [20, 24, 10, 1, 10, 15],
];

fn satellite_widths(kind: usize) -> [(usize, bool); 4] {
    let rates = kind == 5 || kind == 7;
    [
        (if kind >= 4 { 8 } else { 0 }, false),
        (if rates { 4 } else { 0 }, false),
        (10, false),
        (if rates { 14 } else { 0 }, true),
    ]
}

/// Independent field update for source derivatives and corrected expected copies.
pub fn put_bits(bytes: &mut [u8], at: usize, width: usize, value: u32) {
    for bit in 0..width {
        let mask = 1 << (7 - (at + bit) % 8);
        let place = &mut bytes[(at + bit) / 8];
        *place = (*place & !mask) | (((value >> (width - 1 - bit)) as u8 & 1) * mask);
    }
}

pub fn unsigned(bytes: &[u8], at: usize, width: usize) -> u32 {
    (at..at + width).fold(0, |value, bit| {
        value * 2 + u32::from(common::bit_of(bytes, bit))
    })
}

/// Independent bitwise CRC-24Q, polynomial from RTCM framing (`src/rtkcmn.c:162`).
pub fn update_crc(bytes: &mut [u8]) {
    let end = bytes.len() - 3;
    let mut crc = 0_u32;
    for &byte in &bytes[..end] {
        crc ^= u32::from(byte) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x1000000 != 0 {
                crc ^= 0x1864cfb;
            }
        }
    }
    put_bits(bytes, end * 8, 24, crc);
}

/// Serializes a field view only. Expected values come from valid C frames, with
/// one declared equivalent cell added; no production observation encoder called.
pub fn field_bytes(fields: &MsmFields) -> Vec<u8> {
    let mut bits = Vec::new();
    let mut write = |width: usize, value: u32| {
        bits.extend((0..width).rev().map(|bit| ((value >> bit) & 1) as u8));
    };
    for (width, value) in [
        (12, u32::from(fields.number)),
        (12, fields.station),
        (30, fields.time),
        (1, u32::from(fields.sync)),
        (3, fields.issue),
        (15, fields.flags),
    ] {
        write(width, value);
    }
    for satellite in 1..=64 {
        write(1, u32::from(fields.satellites.contains_key(&satellite)));
    }
    for signal in 1..=32 {
        write(1, u32::from(fields.signals.contains(&signal)));
    }
    for &satellite in fields.satellites.keys() {
        for &signal in &fields.signals {
            write(
                1,
                u32::from(fields.cells.contains_key(&(satellite, signal))),
            );
        }
    }
    let kind = usize::from(fields.number % 10);
    for (field, (width, _)) in satellite_widths(kind).into_iter().enumerate() {
        for values in fields.satellites.values() {
            if width > 0 {
                write(width, values[field].unwrap() as u32);
            }
        }
    }
    let keys: Vec<_> = fields
        .satellites
        .keys()
        .flat_map(|&sat| fields.signals.iter().map(move |&sig| (sat, sig)))
        .filter(|key| fields.cells.contains_key(key))
        .collect();
    for (field, &width) in CELL_WIDTHS[kind - 1].iter().enumerate() {
        for key in &keys {
            if width > 0 {
                write(width, fields.cells[key][field].unwrap() as u32);
            }
        }
    }
    let payload_length = bits.len().div_ceil(8);
    let mut bytes = vec![0; 3 + payload_length + 3];
    bytes[0] = 0xd3;
    put_bits(&mut bytes, 14, 10, payload_length as u32);
    for (bit, value) in bits.into_iter().enumerate() {
        put_bits(&mut bytes, 24 + bit, 1, u32::from(value));
    }
    update_crc(&mut bytes);
    bytes
}

/// Reads bits via shared bit accessor, never a second RTCM frame reader.
struct Fields<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl Fields<'_> {
    fn unsigned(&mut self, width: usize) -> u32 {
        let mut value = 0;
        for _ in 0..width {
            value = (value << 1) | u32::from(common::bit_of(self.bytes, self.at));
            self.at += 1;
        }
        value
    }
    fn signed(&mut self, width: usize) -> i32 {
        let raw = self.unsigned(width);
        if raw & (1 << (width - 1)) != 0 {
            (raw | (u32::MAX << width)) as i32
        } else {
            raw as i32
        }
    }
    fn arrays(&mut self, count: usize, widths: &[(usize, bool)]) -> Vec<Vec<Option<i32>>> {
        let mut values = vec![vec![None; widths.len()]; count];
        for (field, &(width, signed)) in widths
            .iter()
            .enumerate()
            .filter(|(_, (width, _))| *width != 0)
        {
            for record in &mut values {
                record[field] = Some(if signed {
                    self.signed(width)
                } else {
                    self.unsigned(width) as i32
                });
            }
        }
        values
    }
}

/// Independent legacy wire fields (`src/rtcm3e.c:339-525,629-790`). Stored integers
/// distinguish absent layout fields from invalid encoded values. Record order stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyFields {
    pub number: u16,
    pub station: u32,
    pub time: u32,
    pub sync: bool,
    pub smoothing: u32,
    pub interval: u32,
    pub records: Vec<LegacySatellite>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacySatellite {
    pub prn: u32,
    pub code: u32,
    pub fcn: Option<u32>,
    pub pseudorange: u32,
    pub phase: i32,
    pub lock: u32,
    pub ambiguity: Option<u32>,
    pub cnr: Option<u32>,
    pub l2: Option<LegacyL2>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyL2 {
    pub code: u32,
    pub difference: i32,
    pub phase: i32,
    pub lock: u32,
    pub cnr: Option<u32>,
}

pub fn legacy_fields(frame: &Rtcm3Frame) -> LegacyFields {
    let bytes = frame.to_bytes();
    let (checked, reader) = common::read_rtcm3_frames(&bytes, 13);
    assert_eq!(checked.len(), 1, "LF complete CRC frame");
    assert_eq!(reader.stats().bad_crc, 0, "LF CRC");
    let mut r = Fields {
        bytes: &bytes,
        at: 24,
    };
    let number = r.unsigned(12) as u16;
    let station = r.unsigned(12);
    let glonass = number >= 1009;
    let extended = number.is_multiple_of(2);
    let dual = matches!(number, 1003 | 1004 | 1011 | 1012);
    let time = r.unsigned(if glonass { 27 } else { 30 });
    let sync = r.unsigned(1) != 0;
    let count = r.unsigned(5);
    let smoothing = r.unsigned(1);
    let interval = r.unsigned(3);
    let mut records = Vec::new();
    for _ in 0..count {
        let prn = r.unsigned(6);
        let code = r.unsigned(1);
        let fcn = glonass.then(|| r.unsigned(5));
        let pseudorange = r.unsigned(if glonass { 25 } else { 24 });
        let phase = r.signed(20);
        let lock = r.unsigned(7);
        let ambiguity = extended.then(|| r.unsigned(if glonass { 7 } else { 8 }));
        let cnr = extended.then(|| r.unsigned(8));
        let l2 = dual.then(|| LegacyL2 {
            code: r.unsigned(2),
            difference: r.signed(14),
            phase: r.signed(20),
            lock: r.unsigned(7),
            cnr: extended.then(|| r.unsigned(8)),
        });
        records.push(LegacySatellite {
            prn,
            code,
            fcn,
            pseudorange,
            phase,
            lock,
            ambiguity,
            cnr,
            l2,
        });
    }
    let end = (bytes.len() - 3) * 8;
    assert!(end - r.at < 8, "LF only byte padding");
    while r.at < end {
        assert_eq!(r.unsigned(1), 0, "LF zero padding");
    }
    LegacyFields {
        number,
        station,
        time,
        sync,
        smoothing,
        interval,
        records,
    }
}

pub fn fields(frame: &rtklib2_formats::rtcm3::Rtcm3Frame) -> MsmFields {
    // Header 24 bits; payload starts with message number. Shared reader verifies CRC.
    let bytes = frame.to_bytes();
    let (checked, reader) = common::read_rtcm3_frames(&bytes, 13);
    assert_eq!(checked.len(), 1, "MF complete CRC frame");
    assert_eq!(reader.stats().bad_crc, 0, "MF CRC");
    let mut reader = Fields {
        bytes: &bytes,
        at: 24,
    };
    let number = reader.unsigned(12) as u16;
    let station = reader.unsigned(12);
    let time = reader.unsigned(30);
    let sync = reader.unsigned(1) != 0;
    let issue = reader.unsigned(3);
    let flags = reader.unsigned(15);
    let satellites: Vec<_> = (1..=64).filter(|_| reader.unsigned(1) != 0).collect();
    let signals: Vec<_> = (1..=32).filter(|_| reader.unsigned(1) != 0).collect();
    let mut keys = Vec::new();
    for &satellite in &satellites {
        for &signal in &signals {
            if reader.unsigned(1) != 0 {
                keys.push((satellite, signal));
            }
        }
    }
    let kind = usize::from(number % 10);
    // Independent C layouts: P, phase, lock, half, CNR, fine rate.
    let sat_widths = satellite_widths(kind);
    let sat_values = reader.arrays(satellites.len(), &sat_widths);
    let cell_widths: Vec<_> = CELL_WIDTHS[kind - 1]
        .iter()
        .enumerate()
        .map(|(i, &width)| (width, i < 2 || i == 5))
        .collect();
    let cell_values = reader.arrays(keys.len(), &cell_widths);
    let end = (bytes.len() - 3) * 8;
    assert!(end - reader.at < 8, "MF only byte padding");
    while reader.at < end {
        assert_eq!(reader.unsigned(1), 0, "MF zero padding");
    }
    MsmFields {
        number,
        station,
        time,
        sync,
        issue,
        flags,
        satellites: satellites.into_iter().zip(sat_values).collect(),
        signals,
        cells: keys.into_iter().zip(cell_values).collect(),
    }
}

pub fn controls(kind: u16) -> Vec<MsmFields> {
    let (frames, _) = common::read_rtcm3_frames(
        &common::read_bytes(&format!("reference/msm_cells63_history_{kind}.rtcm3")),
        31,
    );
    assert_eq!(frames.len(), 3, "MC three C control epochs");
    frames.iter().map(fields).collect()
}

// Original GPS/GLO measurements. Clear only continuation bit 54 of each payload;
// existing frame encoder writes CRC. Each system message completes one epoch.
pub fn choice_input() -> Vec<u8> {
    let mut reader = Rtcm3Reader::new();
    reader.push(&common::read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3"));
    let mut bytes = Vec::new();
    while let Some(frame) = reader.next_frame() {
        if matches!(frame.number(), 1077 | 1087) {
            let mut payload = frame.payload().to_vec();
            const CONTINUATION: usize = 54;
            payload[CONTINUATION / 8] &= !(1 << (7 - CONTINUATION % 8));
            bytes.extend(Rtcm3Frame::from_payload(&payload).unwrap().to_bytes());
        }
    }
    assert_eq!(bytes.len(), 155445, "documented derivative length");
    bytes
}
