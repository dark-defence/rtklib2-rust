//! The frame builders of the live RTK tests: the public values of a stored run as u-blox
//! and RTCM 3 frames. These frames are made up. A test file uses it as `mod live_frames;`.

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_formats::rtcm3::{Rtcm3Encoder, Rtcm3Frame, StationInfo};
use rtklib2_formats::ubx::Frame;

/// An RXM-RAWX frame (header of 16 bytes, 32 bytes for each signal) with the signals of
/// GPS (1C; the second signal as 2L), Galileo (1C, 7Q) and BeiDou (2I, 7I) of the epoch.
/// `lock_ms` rises from epoch to epoch, so the decoder sees no slip from it.
pub fn rawx_frame(epoch: &ObsEpoch, lock_ms: u16) -> Frame {
    let code = |name: &str| Code::from_rinex(name).expect("a code");
    let signals = [
        (System::Gps, code("1C"), 0_u8, 0_u8),
        (System::Gps, code("2W"), 0, 3),
        (System::Galileo, code("1C"), 2, 0),
        (System::Galileo, code("7Q"), 2, 6),
        (System::BeiDou, code("2I"), 3, 0),
        (System::BeiDou, code("7I"), 3, 2),
    ];
    let mut measurements = Vec::new();
    let mut count = 0_u8;
    for record in &epoch.satellites {
        let system = record.satellite.system();
        for signal in &record.signals {
            let Some(&(_, _, gnss, sig)) = signals
                .iter()
                .find(|(of, code, _, _)| *of == system && *code == signal.code)
            else {
                continue;
            };
            let valid =
                u8::from(signal.pseudorange.is_some()) | (u8::from(signal.phase.is_some()) * 0x06);
            measurements.extend(signal.pseudorange.unwrap_or(0.0).to_le_bytes());
            measurements.extend(signal.phase.unwrap_or(0.0).to_le_bytes());
            measurements.extend((signal.doppler.unwrap_or(0.0) as f32).to_le_bytes());
            let prn = record.satellite.prn();
            measurements.extend([gnss, prn, sig, 0]);
            measurements.extend(lock_ms.to_le_bytes());
            // C/N0 45 dB-Hz and the smallest deviations; all made up.
            measurements.extend([45, 1, 1, 1, valid, 0]);
            count += 1;
        }
    }
    let (week, tow) = epoch.time.to_gps_week();
    let mut payload = tow.to_le_bytes().to_vec();
    payload.extend(u16::try_from(week).expect("a week").to_le_bytes());
    payload.extend([18, count, 0, 1, 0, 0]);
    payload.extend(measurements);
    Frame::new(0x02, 0x15, payload).expect("a frame")
}

/// The MSM7 frames of GPS, Galileo and BeiDou of a base epoch. Each signal gets the slot
/// of its frequency.
pub fn msm_frames(encoder: &mut Rtcm3Encoder, epoch: &ObsEpoch) -> Vec<Rtcm3Frame> {
    let numbers = [
        (System::Gps, 1077),
        (System::Galileo, 1097),
        (System::BeiDou, 1127),
    ];
    let mut epoch = epoch.clone();
    epoch
        .satellites
        .retain(|record| numbers.iter().any(|n| n.0 == record.satellite.system()));
    for record in &mut epoch.satellites {
        let system = record.satellite.system();
        let mut used = Vec::new();
        record.signals.retain_mut(|signal| {
            signal.source_slot = signal.code.frequency_index(system);
            let fresh = signal.source_slot.is_some() && !used.contains(&signal.source_slot);
            used.push(signal.source_slot);
            fresh
        });
    }
    let present: Vec<_> = numbers
        .into_iter()
        .filter(|(system, _)| {
            let of = |record: &rtklib2_core::obs::SatObs| record.satellite.system() == *system;
            epoch.satellites.iter().any(of)
        })
        .collect();
    encoder.set_observations(epoch).expect("observations");
    let mut frames = Vec::new();
    for (index, (_, number)) in present.iter().enumerate() {
        let sync = index + 1 < present.len();
        frames.extend(encoder.encode_msm(*number, sync).expect("frames"));
    }
    frames
}

/// The station message and the ephemeris messages 1019, 1042 and 1046 of the run.
pub fn base_head(nav: &Navigation, position: EcefPosition) -> Vec<Rtcm3Frame> {
    let mut encoder = Rtcm3Encoder::new();
    let mut station = StationInfo::default();
    station.position = position;
    encoder.set_station(station);
    let mut frames = vec![encoder.encode(1006, false).expect("1006")];
    for record in nav.ephemerides() {
        let number = match record.satellite.system() {
            System::Gps => 1019,
            System::BeiDou => 1042,
            // An F/NAV record (bit 1 or bit 8 of the data source) is left out.
            System::Galileo if record.code & 0x102 == 0 => 1046,
            _ => continue,
        };
        encoder.set_ephemeris(record.clone());
        frames.push(encoder.encode(number, false).expect("ephemeris"));
    }
    frames
}
