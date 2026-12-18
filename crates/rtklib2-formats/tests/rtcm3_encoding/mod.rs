//! Shared source adapters of RTCM encoder checks. No expected frame supplies input.

use crate::common;
use rtklib2_core::obs::{CodeSelection, ObsEpoch};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
use rtklib2_formats::rtcm3::Rtcm3Encoder;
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
fn source_slots(system: System, types: &[String]) -> BTreeMap<Code, usize> {
    let codes: Vec<_> = types
        .iter()
        .filter_map(|name| Code::from_rinex(&name[1..]))
        .collect();
    let mut slots = BTreeMap::new();
    for slot in 0..CodeSelection::FREQUENCY_INDEXES {
        let mut best = None;
        let mut priority = 0;
        for &code in &codes {
            let rank = code.priority(system).unwrap_or(0);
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
        let next = codes
            .iter()
            .find(|code| !slots.contains_key(code) && code.priority(system).unwrap_or(0) > 0);
        if let Some(&code) = next {
            slots.insert(code, slot);
        } else {
            break;
        }
    }
    slots
}

/// Blank pseudorange with nonzero field LLI still sets C code (`src/rinex.c:914-917`).
/// Reads flag byte only; existing reader owns numeric fields.
fn coded_blank_flags(
    text: &str,
    types: &BTreeMap<System, Vec<String>>,
) -> Vec<BTreeMap<Satellite, BTreeSet<Code>>> {
    let mut epochs: Vec<BTreeMap<Satellite, BTreeSet<Code>>> = Vec::new();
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
            .filter(|(_, name)| name.starts_with('C'))
        {
            if line
                .as_bytes()
                .get(SATELLITE_WIDTH + i * VALUE_WIDTH + LLI_COLUMN)
                .is_some_and(|&lli| lli.is_ascii_digit() && lli != b'0')
            {
                epochs
                    .last_mut()
                    .expect("MS source epoch")
                    .entry(sat)
                    .or_default()
                    .insert(Code::from_rinex(&name[1..]).expect("MS source code"));
            }
        }
    }
    epochs
}

/// C `readrnxobs`/`decode_obsdata`, then `sortobs` and epoch grouping in `rnx2rtcm`.
/// Keeps raw records. Only final C-coded source slots get provenance.
pub fn rinex_epochs(relative: &str) -> Vec<ObsEpoch> {
    let text = std::fs::read_to_string(common::testdata(relative)).expect("MS source RINEX");
    let types = header_types(&text);
    let flags = coded_blank_flags(&text, &types);
    let slots: BTreeMap<_, _> = types
        .iter()
        .map(|(&system, types)| (system, source_slots(system, types)))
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
                        .is_some_and(|codes| codes.contains(&signal.code));
                signal.source_slot = coded
                    .then(|| slots[&record.satellite.system()].get(&signal.code).copied())
                    .flatten();
                signal.doppler = signal.doppler.map(|d| f64::from(d as f32));
                signal.snr = signal.snr.map(|s| f64::from(s as f32));
                signal.lli &= 3;
            }
        }
    }
    source.epochs
}

/// Last retained GLONASS ephemeris in C tof/toe/satellite order wins
/// (`src/rtkcmn.c:3008-3033`, `util/rnx2rtcm/rnx2rtcm.c:219-227`).
pub fn seed_str1_channels(encoder: &mut Rtcm3Encoder) {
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
    for ephemeris in glonass {
        encoder.set_glonass_ephemeris(ephemeris);
    }
}

/// Independent wire fields, C array order (`src/rtcm3e.c:2189-2617`). Values stay raw
/// integers; no encoder conversion, decoder selection or phase tolerance enters checks.
#[derive(Debug)]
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
    fn arrays(&mut self, count: usize, widths: &[(usize, bool)]) -> Vec<Vec<Option<i32>>> {
        let mut values = vec![vec![None; widths.len()]; count];
        for (field, &(width, signed)) in widths
            .iter()
            .enumerate()
            .filter(|(_, (width, _))| *width != 0)
        {
            for record in &mut values {
                let raw = self.unsigned(width);
                record[field] = Some(if signed && raw & (1 << (width - 1)) != 0 {
                    (raw | (u32::MAX << width)) as i32
                } else {
                    raw as i32
                });
            }
        }
        values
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
    let rates = kind == 5 || kind == 7;
    // Independent C layouts: P, phase, lock, half, CNR, fine rate.
    const WIDTHS: [[usize; 6]; 7] = [
        [15, 0, 0, 0, 0, 0],
        [0, 22, 4, 1, 0, 0],
        [15, 22, 4, 1, 0, 0],
        [15, 22, 4, 1, 6, 0],
        [15, 22, 4, 1, 6, 15],
        [20, 24, 10, 1, 10, 0],
        [20, 24, 10, 1, 10, 15],
    ];
    let sat_widths = [
        (if kind >= 4 { 8 } else { 0 }, false),
        (if rates { 4 } else { 0 }, false),
        (10, false),
        (if rates { 14 } else { 0 }, true),
    ];
    let sat_values = reader.arrays(satellites.len(), &sat_widths);
    let cell_widths: Vec<_> = WIDTHS[kind - 1]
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
