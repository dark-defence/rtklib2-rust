//! The solution file (`.pos`): the reader on any bytes, and the writer with the
//! reader.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::coord::{
    EcefPosition, EcefVector, Geodetic, covariance_roots, covariance_to_enu, ecef_to_enu,
    ecef_to_geodetic, geodetic_to_ecef,
};
use rtklib2_core::spp::{Solution, SolutionStatus, Velocity};
use rtklib2_core::time::Time;
use rtklib2_formats::pos::{
    PosAngleForm, PosForm, PosHeader, PosOptions, PosPosition, PosReader, PosTimeForm,
    PosTimeSystem, PosVelocity, PosWriter,
};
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

/// Half of the last printed digit of an angle with 5 decimals of a second of arc
/// (degrees).
const HALF_DMS_DEG: f64 = 0.5e-5 / 3600.0;

/// Separators that the reader can read back: none of them holds a digit, a sign, a
/// point, `/`, `:`, a letter or a line end.
const SEPARATORS: [&str; 6] = ["", "\\t", ",", ";", " | ", "*"];

/// Weeks after the last leap second of the table (2017), so that UTC and JST give
/// each time back.
const WEEKS_AFTER_LEAPS: std::ops::Range<i32> = 1931..2999;

/// A place of a base station.
fn place() -> impl Strategy<Value = EcefPosition> {
    (-89.0_f64..89.0, -180.0_f64..180.0, -100.0_f64..10_000.0).prop_map(|(lat, lon, height)| {
        geodetic_to_ecef(&Geodetic::from_raw([
            lat.to_radians(),
            lon.to_radians(),
            height,
        ]))
    })
}

/// A velocity of made-up values, or none. The covariances have both signs.
fn velocity() -> impl Strategy<Value = Option<Velocity>> {
    let values = (
        prop::array::uniform3(-1e3_f64..1e3),
        prop::array::uniform3(0.0_f64..1e4),
        prop::array::uniform3(-1e4_f64..1e4),
    );
    prop::option::of(values.prop_map(|(ecef, [a, b, c], [ab, bc, ca])| Velocity {
        ecef,
        covariance: [[a, ab, ca], [ab, b, bc], [ca, bc, c]],
        clock_drift: None,
    }))
}

/// Every form of the position, the angles and the time, with a base station.
fn options() -> impl Strategy<Value = PosOptions> {
    let form = prop::sample::select(vec![PosForm::Geodetic, PosForm::Ecef, PosForm::Baseline]);
    let angle = prop::sample::select(vec![
        PosAngleForm::Degrees,
        PosAngleForm::DegreesMinutesSeconds,
    ]);
    let system = prop::sample::select(vec![
        PosTimeSystem::Gps,
        PosTimeSystem::Utc,
        PosTimeSystem::Jst,
    ]);
    let time = prop::sample::select(vec![PosTimeForm::Week, PosTimeForm::Calendar]);
    let separator = prop::sample::select(&SEPARATORS[..]);
    (
        (form, angle, system, time),
        (0_usize..=20, separator, place(), any::<bool>()),
    )
        .prop_map(
            |((form, angle_form, time_system, time_form), (decimals, separator, base, on))| {
                let mut options = PosOptions::default();
                options.form = form;
                options.angle_form = angle_form;
                options.time_system = time_system;
                options.time_form = time_form;
                options.time_decimals = decimals;
                options.separator = separator.to_string();
                options.velocity = on;
                options.base = Some(base);
                options
            },
        )
}

/// The position and the deviations that the writer prints, in the order of the
/// record, and half a print step of each of the three position values.
fn printed(options: &PosOptions, solution: &Solution) -> ([f64; 3], [f64; 6], [f64; 3]) {
    let base = options.base.unwrap();
    let six = |([a, b, c], [d, e, f]): ([f64; 3], [f64; 3])| [a, b, c, d, e, f];
    let half = [HALF_LENGTH_M; 3];
    match options.form {
        PosForm::Ecef => (
            solution.position.into_array(),
            six(covariance_roots(&solution.covariance)),
            half,
        ),
        PosForm::Baseline => {
            let place = ecef_to_geodetic(&base);
            let [rover, base] = [solution.position, base].map(EcefPosition::into_array);
            let vector = std::array::from_fn(|i| rover[i] - base[i]);
            let enu = ecef_to_enu(&place, &EcefVector::from_raw(vector));
            let q = covariance_to_enu(&place, &solution.covariance);
            (enu.into_array(), six(covariance_roots(&q)), half)
        }
        _ => {
            let p = ecef_to_geodetic(&solution.position);
            let d = solution.enu_deviations();
            let angle = match options.angle_form {
                PosAngleForm::DegreesMinutesSeconds => HALF_DMS_DEG,
                _ => HALF_ANGLE_DEG,
            };
            (
                [
                    p.latitude_rad().to_degrees(),
                    p.longitude_rad().to_degrees(),
                    p.height_m(),
                ],
                // Record order: east, north, up; east-north, north-up, up-east.
                [d.east, d.north, d.up, d.north_east, d.up_north, d.east_up],
                [angle, angle, HALF_LENGTH_M],
            )
        }
    }
}

/// Half of the last printed digit of a velocity (m/s).
const HALF_VELOCITY: f64 = 0.5e-5;

/// The velocity read back is the written one within half a step: in the order of
/// the columns of the form, all zero for a solution without a velocity.
fn assert_velocity(
    options: &PosOptions,
    solution: &Solution,
    read: &PosVelocity,
) -> Result<(), TestCaseError> {
    let (axes, deviations) = match solution.velocity {
        None => ([0.0; 3], [0.0; 6]),
        Some(velocity) if options.form == PosForm::Ecef => {
            let ([a, b, c], [d, e, f]) = covariance_roots(&velocity.covariance);
            (velocity.ecef, [a, b, c, d, e, f])
        }
        // East, north, up of the base station, which is not the place of the solution.
        Some(velocity) if options.form == PosForm::Baseline => {
            let place = ecef_to_geodetic(&options.base.unwrap());
            let enu = ecef_to_enu(&place, &EcefVector::from_raw(velocity.ecef));
            let q = covariance_to_enu(&place, &velocity.covariance);
            let ([a, b, c], [d, e, f]) = covariance_roots(&q);
            (enu.into_array(), [a, b, c, d, e, f])
        }
        Some(_) => {
            let [east, north, up] = solution.velocity_enu().unwrap();
            let d = solution.velocity_enu_deviations().unwrap();
            // Record order: east, north, up; east-north, north-up, up-east.
            (
                [east, north, up],
                [d.east, d.north, d.up, d.north_east, d.up_north, d.east_up],
            )
        }
    };
    let got = read.deviations.unwrap();
    let got_deviations = got.axes.into_iter().chain(got.cross.unwrap());
    let pairs = read
        .components
        .into_iter()
        .zip(axes)
        .chain(got_deviations.zip(deviations));
    for (read, written) in pairs {
        prop_assert!((read - written).abs() <= HALF_VELOCITY + SLACK);
    }
    Ok(())
}

/// The writer and the reader of this crate agree in every form: the time within
/// half a step, or 1 ns when that is more. This does not show that their values
/// are those of RTKLIB-EX.
#[test]
fn every_form_is_read_back_within_half_a_step() {
    let strategy = (
        options(),
        prop::collection::vec(solution(), 1..4),
        prop::collection::vec((WEEKS_AFTER_LEAPS, 0.0..604_800.0), 3),
        prop::collection::vec(velocity(), 3),
    );
    check(
        256,
        0x0066_6f72_6d73,
        strategy,
        |(options, mut solutions, times, velocities)| {
            let made = times.into_iter().zip(velocities);
            for (solution, ((week, tow), velocity)) in solutions.iter_mut().zip(made) {
                solution.time = Time::from_gps_week(week, tow).unwrap();
                solution.velocity = velocity;
            }
            let header = PosHeader {
                program: "property".to_string(),
                inputs: Vec::new(),
                first_epoch: solutions[0].time,
                last_epoch: solutions[0].time,
            };
            let mut writer = PosWriter::with_options(Vec::new(), Some(&header), &options).unwrap();
            for solution in &solutions {
                writer.write(solution).unwrap();
            }
            let text = writer.into_inner();
            let records: Result<Vec<_>, _> = PosReader::new(text.as_slice()).unwrap().collect();
            let records = records.unwrap();
            prop_assert_eq!(records.len(), solutions.len());
            // The date and time form prints at most 12 decimals.
            let decimals = match options.time_form {
                PosTimeForm::Calendar => options.time_decimals.min(12),
                _ => options.time_decimals,
            };
            let half_time = 0.5 * 10_f64.powi(-(decimals as i32));
            for (solution, record) in solutions.iter().zip(records) {
                prop_assert!((record.time - solution.time).abs() <= half_time + SLACK);
                prop_assert_eq!(record.status(), Some(solution.status));
                prop_assert_eq!(record.satellites, Some(solution.satellites));
                let (position, deviations, half) = printed(&options, solution);
                let read = match record.position {
                    PosPosition::Geodetic(p) => [
                        p.latitude_rad().to_degrees(),
                        p.longitude_rad().to_degrees(),
                        p.height_m(),
                    ],
                    PosPosition::Ecef(p) => p.into_array(),
                    PosPosition::Baseline { vector, .. } => vector.into_array(),
                    _ => return Err(TestCaseError::fail("another kind of position")),
                };
                for axis in 0..3 {
                    let difference = (read[axis] - position[axis]).abs();
                    // A baseline reads its base station back from its line.
                    let angle = axis < 2 && options.form == PosForm::Geodetic;
                    let slack = if angle { ANGLE_SLACK_DEG } else { SLACK };
                    prop_assert!(
                        difference <= half[axis] + slack,
                        "{difference} on axis {axis}"
                    );
                }
                prop_assert_eq!(record.velocity.is_some(), options.velocity);
                if let Some(velocity) = record.velocity {
                    assert_velocity(&options, solution, &velocity)?;
                }
                let read = record.deviations.unwrap();
                let pairs = read.axes.into_iter().chain(read.cross.unwrap());
                for (read, written) in pairs.zip(deviations) {
                    prop_assert!((read - written).abs() <= HALF_LENGTH_M + SLACK);
                }
            }
            Ok(())
        },
    );
}

/// Any number: also NaN, infinity and huge values.
fn any_value() -> impl Strategy<Value = f64> {
    prop_oneof![
        any::<f64>(),
        -1e9_f64..1e9,
        Just(f64::NAN),
        Just(-0.0),
        Just(f64::INFINITY),
        Just(f64::NEG_INFINITY),
    ]
}

/// No solution and no options make the writer panic.
#[test]
fn any_solution_and_any_options_are_written_or_refused() {
    let strategy = (
        options(),
        (any_value(), any_value(), any_value(), any_value()),
        prop::option::of(prop::array::uniform3(any_value())),
        (any::<usize>(), ".{0,24}"),
        (1_u8..=6, any::<usize>()),
        (
            prop::option::of((any_value(), any_value())),
            prop::option::of(any_value()),
        ),
    );
    check(512, 0x0070_616e_6963, strategy, |input| {
        let (mut options, (a, b, c, shift), base, (decimals, separator), (q, satellites), more) =
            input;
        let (moving, limit) = more;
        options.max_deviation = limit;
        options.base = base.map(EcefPosition::from_raw);
        options.time_decimals = decimals;
        options.separator = separator;
        let solution = Solution {
            time: Time::from_gps_week(1316, 0.0).unwrap() + shift,
            position: EcefPosition::from_raw([a, b, c]),
            covariance: [[a, b, c], [b, c, a], [c, a, b]],
            clock_bias: 0.0,
            time_offsets: Vec::new(),
            status: SolutionStatus::from_q(q).unwrap(),
            satellites,
            age: Some(a),
            ratio: Some(b),
            raim_excluded: None,
            velocity: moving.map(|(v, w)| Velocity {
                ecef: [v, w, v],
                covariance: [[v, w, v], [w, v, w], [v, w, v]],
                clock_drift: None,
            }),
        };
        let header = PosHeader {
            program: String::new(),
            inputs: Vec::new(),
            first_epoch: solution.time,
            last_epoch: solution.time,
        };
        if let Ok(mut writer) = PosWriter::with_options(Vec::new(), Some(&header), &options) {
            writer.write(&solution).unwrap();
        }
        Ok(())
    });
}
