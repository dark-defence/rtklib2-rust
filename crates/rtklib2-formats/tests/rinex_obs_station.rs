//! The station data of an observation header: antenna type, antenna delta, marker
//! name and approximate position. Labels and columns follow RINEX 2.11 and 3.04.
//! Stored files are read for their own header text; some of them were written by the
//! C program RTKLIB-EX.

mod common;

use common::testdata;
use rtklib2_core::coord::{EcefPosition, EnuVector};
use rtklib2_formats::rinex::{ObsStation, RinexObs, read_obs, read_obs_file};

fn stored(name: &str) -> ObsStation {
    read_obs_file(testdata(name)).unwrap().station
}

/// Type and delta, the delta in east, north, up order (m).
fn parts(station: &ObsStation) -> (&str, [f64; 3]) {
    (
        station.antenna_type.as_str(),
        station.antenna_delta.into_array(),
    )
}

#[test]
fn stored_headers_give_their_antenna() {
    for (name, antenna, delta) in [
        (
            "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
            "ASH701945C_M    NONE",
            [0.0, 0.0, 0.004],
        ),
        (
            "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
            "LEIAR25.R3      NONE",
            [0.0; 3],
        ),
        ("rinex/07590920.05o", "TRM29659.00", [0.0; 3]),
    ] {
        assert_eq!(parts(&stored(name)), (antenna, delta), "{name}");
    }
}

// The C program wrote this file from the antenna `0001/ANTENNA` and the delta
// `0.1/0.2/0.3` in height, east, north order (`commands.txt`, runs of convbin).
#[test]
fn station_of_a_file_written_by_c() {
    let station = stored("reference/ubx_20080526_u3.obs");
    assert_eq!(parts(&station), ("ANTENNA", [0.2, 0.3, 0.1]));
}

/// Marker name and position (ECEF, m).
fn place(station: &ObsStation) -> (&str, Option<[f64; 3]>) {
    (
        station.marker_name.as_str(),
        station.position.map(EcefPosition::into_array),
    )
}

// The expected values are the header lines of the files.
#[test]
fn stored_headers_give_their_marker_and_position() {
    for (name, marker, position) in [
        (
            "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
            "STR100AUS",
            Some([-4467103.1933, 2683039.4751, -3666948.7458]),
        ),
        (
            "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
            "STR2",
            Some([-4467075.2351, 2683011.8470, -3667007.0409]),
        ),
        (
            "reference/ubx_20080526_u3.obs",
            "MARKER",
            Some([1000.0, 2000.0, 3000.0]),
        ),
        (
            "reference/station_handover_304.obs",
            "0001",
            Some([-3869297.5138, 3436573.3345, 3717369.3757]),
        ),
        // A blank name and three zeros.
        ("reference/ubx_20080526_tm2_304.obs", "", None),
    ] {
        assert_eq!(place(&stored(name)), (marker, position), "{name}");
    }
}

fn position_line(x: &str, y: &str, z: &str) -> String {
    labelled(&format!("{x:>14}{y:>14}{z:>14}"), "APPROX POSITION XYZ")
}

#[test]
fn a_position_with_a_bad_or_blank_coordinate_is_none() {
    for (fields, want) in [
        (["1.0", "2.0", "3.0"], Some([1.0, 2.0, 3.0])),
        (["0.0", "0.0", "1.0"], Some([0.0, 0.0, 1.0])),
        (["0.0", "0.0", "0.0"], None),
        (["1.0", "abc", "3.0"], None),
        (["1.0", "2.0", ""], None),
        (["1e400", "2.0", "3.0"], None),
    ] {
        let [x, y, z] = fields;
        let station = read(file(&[position_line(x, y, z)]).as_bytes()).station;
        assert_eq!(place(&station).1, want, "{fields:?}");
    }
}

#[test]
fn the_last_position_and_marker_line_win_also_after_a_flag_4() {
    let header = [
        labelled("OLD NAME  ", "MARKER NAME"),
        position_line("1.0", "2.0", "3.0"),
    ];
    let later = [
        " 05  4  2  0  0 30.0000000  4  2\n".to_owned(),
        labelled("NEW NAME", "MARKER NAME"),
        position_line("", "", ""),
    ];
    let obs = read([file(&header), later.concat()].concat().as_bytes());
    assert_eq!(place(&obs.station), ("NEW NAME", None));
}

fn labelled(data: &str, label: &str) -> String {
    format!("{data:<60}{label}\n")
}

/// A RINEX 2 file with one epoch of one satellite, the given lines in the header.
fn file(header: &[String]) -> String {
    [
        labelled(
            "     2.10           OBSERVATION DATA    G (GPS)",
            "RINEX VERSION / TYPE",
        ),
        labelled("     1    C1", "# / TYPES OF OBSERV"),
        header.concat(),
        labelled("", "END OF HEADER"),
        " 05  4  2  0  0  0.0000000  0  1G 3\n".to_owned(),
        "  24767686.375  \n".to_owned(),
    ]
    .concat()
}

fn antenna_line(antenna: &str) -> String {
    labelled(&format!("{:20}{antenna}", "1"), "ANT # / TYPE")
}

fn delta_line(height: &str, east: &str, north: &str) -> String {
    let data = format!("{height:>14}{east:>14}{north:>14}");
    labelled(&data, "ANTENNA: DELTA H/E/N")
}

fn read(text: &[u8]) -> RinexObs {
    read_obs(text).unwrap()
}

#[test]
fn a_header_without_the_lines_gives_the_default() {
    let station = read(file(&[]).as_bytes()).station;
    assert_eq!(station, ObsStation::default());
    assert_eq!(parts(&station), ("", [0.0; 3]));
}

#[test]
fn a_bad_field_of_the_delta_is_zero() {
    for (fields, want) in [
        (["0.1", "abc", ""], [0.0, 0.0, 0.1]),
        (["1e400", "0.2", "0.3"], [0.2, 0.3, 0.0]),
    ] {
        let [height, east, north] = fields;
        let text = file(&[delta_line(height, east, north)]);
        let station = read(text.as_bytes()).station;
        assert_eq!(station.antenna_delta.into_array(), want, "{fields:?}");
    }
}

#[test]
fn lines_after_an_epoch_flag_4_win_for_the_whole_file() {
    let header = [antenna_line("OLD"), delta_line("1.0", "2.0", "3.0")];
    let later = [
        " 05  4  2  0  0 30.0000000  4  2\n".to_owned(),
        antenna_line("NEW"),
        delta_line("4.0", "5.0", "6.0"),
        " 05  4  2  0  1  0.0000000  0  1G 3\n".to_owned(),
        "  24767686.375  \n".to_owned(),
    ];
    let obs = read([file(&header), later.concat()].concat().as_bytes());
    assert_eq!(parts(&obs.station), ("NEW", [5.0, 6.0, 4.0]));
    assert_eq!(obs.epochs.len(), 2);
}

// Columns 21 to 40 are bytes: the field ends inside a character of two bytes.
#[test]
fn a_type_cut_inside_a_character_is_read() {
    let line = antenna_line("ABCDEFGHIJKLMNOPQRS\u{e9}");
    let text = file(&[line, delta_line("0.5", "0.0", "0.0")]);
    let station = read(text.as_bytes()).station;
    assert_eq!(station.antenna_type, "ABCDEFGHIJKLMNOPQRS\u{FFFD}");
    assert_eq!(station.antenna_delta, EnuVector::from_raw([0.0, 0.0, 0.5]));
}
