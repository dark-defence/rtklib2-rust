// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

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

#[cfg(test)]
mod tests {
    use super::*;

    /// A satellite in view at azimuth 0 and elevation 45 deg, used, with 40 dB-Hz.
    fn satellite(system: System, prn: u8) -> NmeaSatellite {
        let satellite = Satellite::new(system, prn).expect("a satellite");
        NmeaSatellite::new(
            satellite,
            Some(0.0),
            Some(core::f64::consts::FRAC_PI_4),
            Some(40.0),
            true,
        )
    }

    /// The fields of each sentence of `text`, without the check sum.
    fn fields(text: &str) -> Vec<Vec<&str>> {
        text.split_terminator("\r\n")
            .map(|line| {
                let (body, sum) = line.split_once('*').expect("a check sum");
                let expected = body[1..].bytes().fold(0u8, |sum, byte| sum ^ byte);
                assert_eq!(sum, format!("{expected:02X}"), "{line}");
                body.split(',').collect()
            })
            .collect()
    }

    /// Satellite ids of NMEA 0183: SBAS 33 to 64, GLONASS 65 to 99, QZSS 01 to 10.
    #[test]
    fn ids_and_talkers_of_each_system() {
        for (system, prn, talker, id, system_id) in [
            (System::Gps, 5, "$GPGSA", "05", "1"),
            (System::Sbas, 120, "$GPGSA", "33", "1"),
            (System::Glonass, 3, "$GLGSA", "67", "2"),
            (System::Galileo, 7, "$GAGSA", "07", "3"),
            (System::BeiDou, 12, "$GBGSA", "12", "4"),
            (System::Qzss, 193, "$GQGSA", "01", "5"),
            (System::Navic, 2, "$GIGSA", "02", "6"),
        ] {
            let text = gsa(true, &[satellite(system, prn)]);
            let gsa_fields = &fields(&text)[0];
            assert_eq!(
                (gsa_fields[0], gsa_fields[3], gsa_fields[18]),
                (talker, id, system_id)
            );
            let text = gsv(&[satellite(system, prn)]);
            assert_eq!(fields(&text)[0][4], id);
            assert_eq!(fields(&text)[0][0], talker.replace("GSA", "GSV"));
        }
    }

    /// GPS with SBAS are two systems: talker GN, one group. GSV never has GN.
    #[test]
    fn mixed_systems_have_the_talker_gn_in_gsa_only() {
        let two = [satellite(System::Sbas, 120), satellite(System::Gps, 5)];
        let text = gsa(false, &two);
        let lines = fields(&text);
        assert_eq!(lines.len(), 1);
        assert_eq!(&lines[0][..5], ["$GNGSA", "A", "1", "05", "33"]);
        assert_eq!(fields(&gsv(&two))[0][0], "$GPGSV");

        let both = [satellite(System::Glonass, 1), satellite(System::Gps, 5)];
        let text = gsa(true, &both);
        let lines = fields(&text);
        assert_eq!((lines[0][0], lines[1][0]), ("$GNGSA", "$GNGSA"));
        assert_eq!((lines[0][18], lines[1][18]), ("1", "2"));
    }

    #[test]
    fn a_group_keeps_12_used_and_36_in_view() {
        let many: Vec<NmeaSatellite> = (1..=37).map(|prn| satellite(System::BeiDou, prn)).collect();
        let text = gsa(true, &many[..13]);
        assert_eq!(fields(&text)[0][3..15].first(), Some(&"01"));
        assert_eq!(fields(&text)[0][14], "12");
        assert_eq!(fields(&text)[0].len(), 19);

        let text = gsv(&many);
        let lines = fields(&text);
        assert_eq!(lines.len(), 9);
        assert_eq!(&lines[8][1..4], ["9", "9", "36"]);
        assert_eq!(lines[8][16], "36");
    }

    /// An empty place is an empty field; 5 satellites give a second sentence with 3.
    #[test]
    fn empty_places() {
        let five: Vec<NmeaSatellite> = (1..=5).map(|prn| satellite(System::Gps, prn)).collect();
        let text = gsv(&five);
        let second = &fields(&text)[1];
        assert_eq!(second.len(), 21);
        assert_eq!(second[4], "05");
        assert!(second[8..20].iter().all(|field| field.is_empty()));
        assert_eq!(second[20], "0");
    }

    #[test]
    fn no_satellite_gives_no_sentence() {
        assert_eq!((gsa(true, &[]), gsv(&[])), (String::new(), String::new()));
        let mut unused = satellite(System::Gps, 5);
        unused.used = false;
        unused.elevation = None;
        assert_eq!(gsa(true, &[unused]), "");
        assert_eq!(gsv(&[unused]), "");
    }

    /// A satellite at or below the horizon, or without elevation, is not in view.
    #[test]
    fn only_satellites_above_the_horizon_are_in_view() {
        let mut low = satellite(System::Gps, 1);
        low.elevation = Some(0.0);
        let mut unknown = satellite(System::Gps, 2);
        unknown.elevation = None;
        let text = gsv(&[low, unknown, satellite(System::Gps, 3)]);
        assert_eq!(&fields(&text)[0][3..5], ["01", "03"]);
    }

    #[test]
    fn the_order_of_the_input_does_not_matter() {
        let mut list = vec![
            satellite(System::Gps, 9),
            satellite(System::Glonass, 2),
            satellite(System::Gps, 1),
        ];
        let (gsa_text, gsv_text) = (gsa(true, &list), gsv(&list));
        list.reverse();
        assert_eq!((gsa(true, &list), gsv(&list)), (gsa_text, gsv_text));
    }

    /// Known difference KD-NM2: an azimuth of 359.5 deg or more prints as 000. A negative
    /// azimuth is turned by 360. An unknown signal strength prints 00.
    #[test]
    fn azimuth_and_signal_strength() {
        for (degrees, printed) in [
            (359.6_f64, "000"),
            (359.4, "359"),
            (-90.0, "270"),
            (-0.2, "000"),
        ] {
            let mut one = satellite(System::Gps, 1);
            one.azimuth = Some(degrees.to_radians());
            one.snr = None;
            let text = gsv(&[one]);
            assert_eq!(&fields(&text)[0][6..8], [printed, "00"], "{degrees}");
        }
    }

    /// Less than 4 satellites give no DOP values.
    #[test]
    fn too_few_satellites_give_zero_dop() {
        let three: Vec<NmeaSatellite> = (1..=3).map(|prn| satellite(System::Gps, prn)).collect();
        assert_eq!(
            &fields(&gsa(true, &three))[0][15..18],
            ["0.0", "0.0", "0.0"]
        );
    }
}
