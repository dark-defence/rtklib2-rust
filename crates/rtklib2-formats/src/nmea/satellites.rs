//! The GSA and GSV sentences: the satellites of one epoch.

use alloc::{format, string::String, vec::Vec};

use rtklib2_core::{
    geometry::dops,
    rtk::SatelliteStatus,
    sat::{Satellite, System},
    spp::SppSatellite,
};

use super::finish;

/// Systems of one group of GSA and GSV with the talker and the NMEA system id of the group,
/// in the order of the sentences. RTKLIB-EX values.
const GROUPS: [(&[System], &str, u8); 6] = [
    (&[System::Gps, System::Sbas], "GP", 1),
    (&[System::Glonass], "GL", 2),
    (&[System::Galileo], "GA", 3),
    (&[System::BeiDou], "GB", 4),
    (&[System::Qzss], "GQ", 5),
    (&[System::Navic], "GI", 6),
];

/// Talker of GSA when the used satellites are of more than one system.
const MIXED_TALKER: &str = "GN";

/// Satellite places of one GSA sentence, and the most used satellites of a group.
const GSA_PLACES: usize = 12;

/// Most satellites in view of a group in GSV. RTKLIB-EX value.
const GSV_MOST: usize = 36;

/// Satellite places of one GSV sentence.
const GSV_PLACES: usize = 4;

/// Subtracted from a SBAS PRN to get the satellite id of NMEA 0183 (33 to 64).
const SBAS_OFFSET: i16 = 87;
/// Added to a GLONASS slot to get the satellite id of NMEA 0183 (65 to 99).
const GLONASS_OFFSET: i16 = 64;
/// Subtracted from a QZSS PRN to get the satellite id of NMEA 0183 (01 to 10).
const QZSS_OFFSET: i16 = 192;

/// One satellite of an epoch, as GSA and GSV show it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NmeaSatellite {
    /// The satellite.
    pub satellite: Satellite,
    /// Azimuth (rad); `None` when unknown.
    pub azimuth: Option<f64>,
    /// Elevation (rad); `None` when unknown.
    pub elevation: Option<f64>,
    /// Signal strength (dB-Hz) of the first frequency; `None` when unknown.
    pub snr: Option<f64>,
    /// The satellite was used by the single point position.
    pub used: bool,
}

impl NmeaSatellite {
    /// Makes a satellite from its values. The angles are in radians, the signal strength in
    /// dB-Hz.
    pub fn new(
        satellite: Satellite,
        azimuth: Option<f64>,
        elevation: Option<f64>,
        snr: Option<f64>,
        used: bool,
    ) -> NmeaSatellite {
        NmeaSatellite {
            satellite,
            azimuth,
            elevation,
            snr,
            used,
        }
    }
}

impl From<&SppSatellite> for NmeaSatellite {
    fn from(status: &SppSatellite) -> NmeaSatellite {
        NmeaSatellite::new(
            status.satellite,
            status.azimuth,
            status.elevation,
            status.snr,
            status.used,
        )
    }
}

impl From<&SatelliteStatus> for NmeaSatellite {
    /// Used means used by the single point position of the rover; the signal strength is
    /// that of the first frequency.
    fn from(status: &SatelliteStatus) -> NmeaSatellite {
        NmeaSatellite::new(
            status.satellite,
            status.azimuth,
            status.elevation,
            status.frequencies.first().and_then(|one| one.snr_rover),
            status.spp_valid,
        )
    }
}

/// The satellite id of NMEA 0183.
fn id(satellite: Satellite) -> i16 {
    let prn = i16::from(satellite.prn());
    match satellite.system() {
        System::Sbas => prn - SBAS_OFFSET,
        System::Glonass => prn + GLONASS_OFFSET,
        System::Qzss => prn - QZSS_OFFSET,
        _ => prn,
    }
}

/// The satellites of `satellites` that `keep` takes, ordered by satellite.
fn selected(
    satellites: &[NmeaSatellite],
    keep: impl Fn(&NmeaSatellite) -> bool,
) -> Vec<&NmeaSatellite> {
    let mut list: Vec<&NmeaSatellite> = satellites.iter().filter(|one| keep(one)).collect();
    list.sort_by_key(|one| one.satellite);
    list
}

/// The GSA sentences of the used satellites, with `\r\n` after each: one for each group of
/// systems that has a used satellite (GPS with SBAS, GLONASS, Galileo, BeiDou, QZSS,
/// NavIC). No used satellite gives the empty text.
///
/// The fields are: `A`; `3` with a position (`fix`), else `1`; 12 places for satellite ids,
/// with the first 12 satellites of the group; PDOP, HDOP and VDOP of all used satellites
/// of all groups (0.0 when they give none, for example with less than 4); the NMEA system
/// id. The talker is `GN` when the used satellites are of more than one system (GPS and
/// SBAS count as two), else that of the group.
///
/// ```
/// use rtklib2_core::sat::{Satellite, System};
/// use rtklib2_formats::nmea::{NmeaSatellite, gsa};
///
/// let gps = Satellite::new(System::Gps, 5).expect("a GPS satellite");
/// let one = NmeaSatellite::new(gps, None, None, None, true);
/// assert_eq!(
///     gsa(true, &[one]),
///     "$GPGSA,A,3,05,,,,,,,,,,,,0.0,0.0,0.0,1*2A\r\n"
/// );
/// ```
pub fn gsa(fix: bool, satellites: &[NmeaSatellite]) -> String {
    let used = selected(satellites, |one| one.used);
    let angles: Vec<(f64, f64)> = used
        .iter()
        .filter_map(|one| Some((one.azimuth?, one.elevation?)))
        .collect();
    let (pdop, hdop, vdop) = match dops(&angles, 0.0) {
        Some(dops) => (dops.pdop, dops.hdop, dops.vdop),
        None => (0.0, 0.0, 0.0),
    };
    let mut systems: Vec<System> = used.iter().map(|one| one.satellite.system()).collect();
    systems.dedup();
    let mode = if fix { 3 } else { 1 };
    let mut text = String::new();
    for (group, talker, system_id) in GROUPS {
        let members: Vec<i16> = used
            .iter()
            .filter(|one| group.contains(&one.satellite.system()))
            .take(GSA_PLACES)
            .map(|one| id(one.satellite))
            .collect();
        if members.is_empty() {
            continue;
        }
        let talker = if systems.len() > 1 {
            MIXED_TALKER
        } else {
            talker
        };
        let mut body = format!("{talker}GSA,A,{mode}");
        for place in 0..GSA_PLACES {
            match members.get(place) {
                Some(member) => body.push_str(&format!(",{member:02}")),
                None => body.push(','),
            }
        }
        body.push_str(&format!(",{pdop:.1},{hdop:.1},{vdop:.1},{system_id}"));
        text.push_str(&finish(&body));
    }
    text
}

/// The text of one satellite of GSV: id, elevation, azimuth from 0 to 359 and signal
/// strength.
fn view(one: &NmeaSatellite) -> String {
    let elevation = one.elevation.unwrap_or(0.0).to_degrees();
    let mut azimuth = one.azimuth.unwrap_or(0.0).to_degrees();
    if azimuth < 0.0 {
        azimuth += 360.0;
    }
    let mut azimuth = format!("{azimuth:03.0}");
    // Known difference KD-NM2.
    if azimuth == "360" {
        azimuth = String::from("000");
    }
    let snr = one.snr.unwrap_or(0.0);
    format!(
        ",{:02},{elevation:02.0},{azimuth},{snr:02.0}",
        id(one.satellite)
    )
}

/// The GSV sentences of the satellites above the horizon, used or not, with `\r\n` after
/// each. A satellite without elevation is not in view. No satellite in view gives the empty
/// text.
///
/// Each group of systems of [`gsa`] has its own sentences with its own talker, never `GN`,
/// with up to 4 satellites for each sentence and the first 36 satellites of the group. The
/// fields are: number of sentences of the group; number of this sentence; satellites in
/// view; 4 places with id, elevation (deg), azimuth (deg) and signal strength (dB-Hz, `00`
/// when unknown); signal id `0` (all signals).
///
/// ```
/// use rtklib2_core::sat::{Satellite, System};
/// use rtklib2_formats::nmea::{NmeaSatellite, gsv};
///
/// let gps = Satellite::new(System::Gps, 5).expect("a GPS satellite");
/// let one = NmeaSatellite::new(gps, Some(1.0), Some(0.5), Some(44.0), false);
/// assert_eq!(gsv(&[one]), "$GPGSV,1,1,01,05,29,057,44,,,,,,,,,,,,,0*58\r\n");
/// ```
pub fn gsv(satellites: &[NmeaSatellite]) -> String {
    let visible = selected(satellites, |one| one.elevation.is_some_and(|el| el > 0.0));
    let mut text = String::new();
    for (group, talker, _) in GROUPS {
        let members: Vec<String> = visible
            .iter()
            .filter(|one| group.contains(&one.satellite.system()))
            .take(GSV_MOST)
            .map(|one| view(one))
            .collect();
        let sentences = members.len().div_ceil(GSV_PLACES);
        for (index, four) in members.chunks(GSV_PLACES).enumerate() {
            let mut body = format!("{talker}GSV,{sentences},{},{:02}", index + 1, members.len());
            for place in 0..GSV_PLACES {
                body.push_str(four.get(place).map_or(",,,,", String::as_str));
            }
            body.push_str(",0");
            text.push_str(&finish(&body));
        }
    }
    text
}
