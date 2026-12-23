//! The solution file (`.pos`): the reader on any bytes, and the writer with the
//! reader.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::coord::{Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_core::time::Time;
use rtklib2_formats::pos::{PosHeader, PosPosition, PosReader, PosWriter};
use std::cell::Cell;
use std::io::BufReader;

/// Pieces of solution files, so that the made-up input reaches more than the first
/// check of a line.
const PIECES: [&str; 30] = [
    "% ",
    "%  GPST latitude(deg) longitude(deg) height(m)\r\n",
    "%  UTC x-ecef(m),y-ecef(m),z-ecef(m)\n",
    "%  JST e-baseline(m) n-baseline(m) u-baseline(m)\n",
    "%  GPST latitude(d'\") longitude(d'\") height(m)\n",
    "% ref pos   : 35.1 139.2 55.4\n",
    "% (lat/lon/height=WGS84/geodetic)\n",
    "+SITE/INF\n",
    "$GPGGA,",
    "$POS,",
    "1316 518400.000 35.5 139.5 10.0 1 7 0.1 0.2 0.3 0.01 0.02 0.03 0.0 2.5\n",
    "2005/04/02 00:00:30.000,1.0,2.0,3.0,5\n",
    "2005/04/02",
    "00:00:30.000",
    "1316",
    "518400.000",
    "-0",
    "-90",
    "180",
    "1e308",
    "nan",
    "-inf",
    "12ab",
    " ",
    ",",
    "\t",
    "/",
    ":",
    "\n",
    "\r",
];

/// One part of an input: any bytes, a piece of a solution file, or a line that is
/// too long.
fn part() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        4 => prop::collection::vec(any::<u8>(), 0..24),
        8 => prop::sample::select(&PIECES[..]).prop_map(|piece| piece.as_bytes().to_vec()),
        1 => Just(vec![b'9'; 5000]),
    ]
}

#[test]
fn any_bytes_give_bounded_items_and_an_end() {
    let (records, errors) = (Cell::new(0_usize), Cell::new(0_usize));
    let strategy = prop::collection::vec(part(), 0..40).prop_map(|parts| parts.concat());
    check(256, 0x706f_735f, strategy, |bytes| {
        let ends = bytes.iter().filter(|&&b| b == b'\n').count();
        let lines = ends + usize::from(bytes.last().is_some_and(|&b| b != b'\n'));
        // A line gives at most two items.
        let limit = 2 * lines + 1;
        let mut reader = PosReader::new(BufReader::with_capacity(7, bytes.as_slice())).unwrap();
        let mut items = 0;
        for item in reader.by_ref().take(limit + 1) {
            items += 1;
            match item {
                Ok(record) => {
                    records.set(records.get() + 1);
                    let _ = record.to_solution();
                }
                Err(_) => errors.set(errors.get() + 1),
            }
        }
        prop_assert!(items <= limit, "{items} items of {lines} lines");
        prop_assert!(reader.next().is_none());
        Ok(())
    });
    assert!(records.get() > 0 && errors.get() > 0);
}

/// Half of the last printed digit of the time (s), of an angle (degrees) and of a
/// length (m), as the writer prints them.
const HALF_TIME_S: f64 = 0.5e-3;
const HALF_ANGLE_DEG: f64 = 0.5e-9;
const HALF_LENGTH_M: f64 = 0.5e-4;

/// Room for the rounding of `f64` next to a half step.
const SLACK: f64 = 1e-9;
const ANGLE_SLACK_DEG: f64 = 1e-12;

/// A solution of made-up values. The week and the time of week reach the week end,
/// and the covariances have both signs.
fn solution() -> impl Strategy<Value = Solution> {
    let time = (
        0_i32..2999,
        prop_oneof![0.0..604_800.0, 604_799.999..604_800.0],
    );
    let place = (-89.9_f64..89.9, -180.0_f64..180.0, -1000.0_f64..100_000.0);
    let variances = prop::array::uniform3(0.0_f64..1e6);
    let covariances = prop::array::uniform3(-1e6_f64..1e6);
    let counts = (1_u8..=6, 0_usize..1000);
    (time, place, variances, covariances, counts).prop_map(
        |((week, tow), (lat, lon, height), [a, b, c], [ab, bc, ca], (q, satellites))| Solution {
            time: Time::from_gps_week(week, tow).unwrap(),
            position: geodetic_to_ecef(&Geodetic::from_raw([
                lat.to_radians(),
                lon.to_radians(),
                height,
            ])),
            covariance: [[a, ab, ca], [ab, b, bc], [ca, bc, c]],
            clock_bias: 0.0,
            time_offsets: Vec::new(),
            status: SolutionStatus::from_q(q).unwrap(),
            satellites,
            age: None,
            ratio: None,
            raim_excluded: None,
            velocity: None,
        },
    )
}

/// The writer and the reader of this crate agree. This does not show that their
/// values are those of RTKLIB-EX.
#[test]
fn written_solutions_are_read_back_within_half_a_step() {
    let header = |first_epoch| PosHeader {
        program: "property".to_string(),
        inputs: Vec::new(),
        first_epoch,
        last_epoch: first_epoch,
    };
    let strategy = prop::collection::vec(solution(), 1..6);
    check(128, 0x0072_6f75_6e64, strategy, |solutions| {
        let mut writer = PosWriter::new(Vec::new(), &header(solutions[0].time)).unwrap();
        for solution in &solutions {
            writer.write(solution).unwrap();
        }
        let text = writer.into_inner();
        let records: Result<Vec<_>, _> = PosReader::new(text.as_slice()).unwrap().collect();
        let records = records.unwrap();
        prop_assert_eq!(records.len(), solutions.len());
        for (solution, record) in solutions.iter().zip(records) {
            prop_assert!((record.time - solution.time).abs() <= HALF_TIME_S + SLACK);
            prop_assert_eq!(record.status(), Some(solution.status));
            prop_assert_eq!(record.satellites, Some(solution.satellites));
            let PosPosition::Geodetic(read) = record.position else {
                return Err(TestCaseError::fail("position is not geodetic"));
            };
            let written = ecef_to_geodetic(&solution.position);
            for (read, written) in [
                (read.latitude_rad(), written.latitude_rad()),
                (read.longitude_rad(), written.longitude_rad()),
            ] {
                let difference = (read - written).to_degrees().abs();
                prop_assert!(difference <= HALF_ANGLE_DEG + ANGLE_SLACK_DEG);
            }
            prop_assert!((read.height_m() - written.height_m()).abs() <= HALF_LENGTH_M + SLACK);
            let expected = solution.enu_deviations();
            let deviations = record.deviations.unwrap();
            let pairs = deviations
                .axes
                .into_iter()
                .zip([expected.east, expected.north, expected.up])
                .chain(deviations.cross.unwrap().into_iter().zip([
                    expected.north_east,
                    expected.up_north,
                    expected.east_up,
                ]));
            for (read, written) in pairs {
                prop_assert!((read - written).abs() <= HALF_LENGTH_M + SLACK);
            }
        }
        Ok(())
    });
}
