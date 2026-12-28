// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The columns of a solution line after the time, and the base station line: their
//! names, widths and texts for each position form.

use super::{PosAngleForm, PosForm, PosHeight, PosOptions};
use crate::angle::{self, SEXAGESIMAL_STEP};
use rtklib2_core::coord::{
    EcefPosition, EcefVector, covariance_roots, covariance_to_enu, ecef_to_enu, ecef_to_geodetic,
};
use rtklib2_core::geoid::geoid_height;
use rtklib2_core::spp::Solution;

/// Width and decimals of latitude and longitude in degrees.
/// RTKLIB-EX value.
const ANGLE_WIDTH: usize = 14;
const ANGLE_DECIMALS: usize = 9;

/// Width of the name of an angle in degrees, minutes and seconds.
/// RTKLIB-EX value.
const DMS_NAME_WIDTH: usize = 16;

/// Width of the degrees and of the minutes of an angle of a solution line, width and
/// decimals of the seconds.
/// RTKLIB-EX value.
const DMS_DEGREES_WIDTH: usize = 4;
const DMS_MINUTES_WIDTH: usize = 2;
const DMS_SECONDS_WIDTH: usize = 8;
const DMS_SECONDS_DECIMALS: usize = 5;

/// Width of the degrees of the latitude of the base station line in degrees, minutes and
/// seconds. RTKLIB-EX value.
const BASE_DMS_LATITUDE_WIDTH: usize = 3;

/// Width of latitude and longitude of the base station line in degrees.
/// RTKLIB-EX value.
const BASE_ANGLE_WIDTHS: [usize; 2] = [13, 14];

/// Unit of the arc seconds of 5 decimals: `pow(0.1, 5)` in `f64`, which is not the
/// number `1e-5`. RTKLIB-EX value.
const DMS_SECOND_UNIT: f64 = 1.000_000_000_000_000_3e-5;

/// Width and decimals of a length in XYZ or in east, north, up.
/// RTKLIB-EX value.
const VECTOR_WIDTH: usize = 14;
const LENGTH_DECIMALS: usize = 4;

/// Width of the height.
/// RTKLIB-EX value.
const HEIGHT_WIDTH: usize = 10;

/// Width of Q and of the number of satellites.
/// RTKLIB-EX value.
const COUNT_WIDTH: usize = 3;

/// Width and decimals of a standard deviation.
/// RTKLIB-EX value.
const DEVIATION_WIDTH: usize = 8;
const DEVIATION_DECIMALS: usize = 4;

/// Width and decimals of the age.
/// RTKLIB-EX value.
const AGE_WIDTH: usize = 6;
const AGE_DECIMALS: usize = 2;

/// Width and decimals of the ratio.
/// RTKLIB-EX value.
const RATIO_WIDTH: usize = 6;
const RATIO_DECIMALS: usize = 1;

/// The position names of each form, with their width.
/// RTKLIB-EX value.
const GEODETIC_NAMES: [(&str, usize); 3] = [
    ("latitude(deg)", ANGLE_WIDTH),
    ("longitude(deg)", ANGLE_WIDTH),
    ("height(m)", HEIGHT_WIDTH),
];
const DMS_NAMES: [(&str, usize); 3] = [
    ("latitude(d'\")", DMS_NAME_WIDTH),
    ("longitude(d'\")", DMS_NAME_WIDTH),
    ("height(m)", HEIGHT_WIDTH),
];
const ECEF_NAMES: [(&str, usize); 3] = [
    ("x-ecef(m)", VECTOR_WIDTH),
    ("y-ecef(m)", VECTOR_WIDTH),
    ("z-ecef(m)", VECTOR_WIDTH),
];
const BASELINE_NAMES: [(&str, usize); 3] = [
    ("e-baseline(m)", VECTOR_WIDTH),
    ("n-baseline(m)", VECTOR_WIDTH),
    ("u-baseline(m)", VECTOR_WIDTH),
];

/// The names of the six deviation columns of each form. In the degrees, minutes and
/// seconds form RTKLIB-EX names the sixth column `sdue(m)`, although it holds the
/// up-north value. RTKLIB-EX value.
const GEODETIC_DEVIATIONS: [&str; 6] = [
    "sdn(m)", "sde(m)", "sdu(m)", "sdne(m)", "sdeu(m)", "sdun(m)",
];
const DMS_DEVIATIONS: [&str; 6] = [
    "sdn(m)", "sde(m)", "sdu(m)", "sdne(m)", "sdeu(m)", "sdue(m)",
];
const ECEF_DEVIATIONS: [&str; 6] = [
    "sdx(m)", "sdy(m)", "sdz(m)", "sdxy(m)", "sdyz(m)", "sdzx(m)",
];
const BASELINE_DEVIATIONS: [&str; 6] = [
    "sde(m)", "sdn(m)", "sdu(m)", "sden(m)", "sdnu(m)", "sdue(m)",
];

/// The names of the nine velocity columns in north, east, up, in XYZ and of the
/// baseline form (east, north, up). RTKLIB-EX value.
const ENU_VELOCITY_NAMES: [&str; 9] = [
    "vn(m/s)", "ve(m/s)", "vu(m/s)", "sdvn", "sdve", "sdvu", "sdvne", "sdveu", "sdvun",
];
const ECEF_VELOCITY_NAMES: [&str; 9] = [
    "vx(m/s)", "vy(m/s)", "vz(m/s)", "sdvx", "sdvy", "sdvz", "sdvxy", "sdvyz", "sdvzx",
];

const BASELINE_VELOCITY_NAMES: [&str; 9] = [
    "ve(m/s)", "vn(m/s)", "vu(m/s)", "sdve", "sdvn", "sdvu", "sdven", "sdvnu", "sdvue",
];

/// Width of each of the nine velocity columns and of their names.
/// RTKLIB-EX value.
const VELOCITY_WIDTHS: [usize; 9] = [10, 10, 10, 9, 8, 8, 8, 8, 8];

/// Decimals of the velocity and of its deviations.
/// RTKLIB-EX value.
const VELOCITY_DECIMALS: usize = 5;

/// The word of the legend line that names the position form.
/// RTKLIB-EX value.
pub(super) fn legend_word(form: PosForm, height: PosHeight) -> &'static str {
    match form {
        PosForm::Geodetic | PosForm::Nmea => match height {
            PosHeight::Ellipsoidal => "lat/lon/height=WGS84/ellipsoidal",
            PosHeight::Geodetic => "lat/lon/height=WGS84/geodetic",
        },
        PosForm::Ecef => "x/y/z-ecef=WGS84",
        PosForm::Baseline => "e/n/u-baseline=WGS84",
    }
}

/// The names of the columns after the time, each right-aligned in its width.
pub(super) fn names(options: &PosOptions) -> Vec<String> {
    let (position, deviations) = match (options.form, options.angle_form) {
        (PosForm::Geodetic | PosForm::Nmea, PosAngleForm::Degrees) => {
            (GEODETIC_NAMES, GEODETIC_DEVIATIONS)
        }
        (PosForm::Geodetic | PosForm::Nmea, PosAngleForm::DegreesMinutesSeconds) => {
            (DMS_NAMES, DMS_DEVIATIONS)
        }
        (PosForm::Ecef, _) => (ECEF_NAMES, ECEF_DEVIATIONS),
        (PosForm::Baseline, _) => (BASELINE_NAMES, BASELINE_DEVIATIONS),
    };
    let velocity = match options.form {
        PosForm::Geodetic | PosForm::Nmea => ENU_VELOCITY_NAMES,
        PosForm::Ecef => ECEF_VELOCITY_NAMES,
        PosForm::Baseline => BASELINE_VELOCITY_NAMES,
    };
    let velocity = velocity.into_iter().zip(VELOCITY_WIDTHS);
    position
        .into_iter()
        .chain([("Q", COUNT_WIDTH), ("ns", COUNT_WIDTH)])
        .chain(deviations.map(|name| (name, DEVIATION_WIDTH)))
        .chain([("age(s)", AGE_WIDTH), ("ratio", RATIO_WIDTH)])
        .chain(velocity.filter(|_| options.velocity))
        .map(|(name, width)| format!("{name:>width$}"))
        .collect()
}

/// A number with a width and decimals, as the `printf` conversion `%<width>.<decimals>f`.
fn number(value: f64, width: usize, decimals: usize) -> String {
    format!("{value:width$.decimals$}")
}

/// The degrees, minutes and seconds of `angle_deg`, each as its own field. The degrees
/// keep the minus sign, also `-0`. An angle that is not finite prints as it is, with
/// minutes and seconds `NaN`.
fn dms_fields(angle_deg: f64, degrees_width: usize) -> [String; 3] {
    let (degrees, minutes, seconds) = if angle_deg.is_finite() {
        let parts = angle::split(angle_deg, DMS_SECOND_UNIT);
        debug_assert!(parts.minutes < SEXAGESIMAL_STEP);
        let degrees = if parts.negative {
            -parts.degrees
        } else {
            parts.degrees
        };
        (degrees, parts.minutes, parts.seconds)
    } else {
        (angle_deg, f64::NAN, f64::NAN)
    };
    // `printf` pads a value that is not finite with blanks, not with zeros.
    let zero_filled = |value: f64, width: usize, decimals: usize| {
        if value.is_finite() {
            format!("{value:0width$.decimals$}")
        } else {
            number(value, width, decimals)
        }
    };
    [
        number(degrees, degrees_width, 0),
        zero_filled(minutes, DMS_MINUTES_WIDTH, 0),
        zero_filled(seconds, DMS_SECONDS_WIDTH, DMS_SECONDS_DECIMALS),
    ]
}

/// The fields of latitude, longitude and height; the angles are in radians. `widths` are
/// the widths of the degrees of latitude and longitude.
fn geodetic_fields(
    position: &EcefPosition,
    angle_form: PosAngleForm,
    height: PosHeight,
    widths: [usize; 2],
) -> Vec<String> {
    let position = ecef_to_geodetic(position);
    let angles = [position.latitude_rad(), position.longitude_rad()];
    let mut fields = Vec::new();
    for (angle, width) in angles.into_iter().zip(widths) {
        match angle_form {
            PosAngleForm::Degrees => {
                fields.push(number(angle.to_degrees(), width, ANGLE_DECIMALS));
            }
            PosAngleForm::DegreesMinutesSeconds => {
                fields.extend(dms_fields(angle.to_degrees(), width));
            }
        }
    }
    let height_m = match height {
        PosHeight::Ellipsoidal => position.height_m(),
        PosHeight::Geodetic => position.height_m() - geoid_height(&position),
    };
    fields.push(number(height_m, HEIGHT_WIDTH, LENGTH_DECIMALS));
    fields
}

/// Three lengths, each in the width of a vector column.
fn vector_fields(values: [f64; 3]) -> Vec<String> {
    values
        .map(|value| number(value, VECTOR_WIDTH, LENGTH_DECIMALS))
        .to_vec()
}

/// The position fields and the six deviations of a solution, in the order of the
/// columns of the form.
fn position_and_deviations(solution: &Solution, options: &PosOptions) -> (Vec<String>, [f64; 6]) {
    let six = |([a, b, c], [d, e, f]): ([f64; 3], [f64; 3])| [a, b, c, d, e, f];
    match (options.form, options.base) {
        (PosForm::Ecef, _) => (
            vector_fields(solution.position.into_array()),
            six(covariance_roots(&solution.covariance)),
        ),
        (PosForm::Baseline, Some(base)) => {
            let place = ecef_to_geodetic(&base);
            let [rover, base] = [solution.position, base].map(EcefPosition::into_array);
            let vector = std::array::from_fn(|axis| rover[axis] - base[axis]);
            let enu = ecef_to_enu(&place, &EcefVector::from_raw(vector));
            let covariance = covariance_to_enu(&place, &solution.covariance);
            (
                vector_fields(enu.into_array()),
                six(covariance_roots(&covariance)),
            )
        }
        // A writer of a baseline has a base station.
        (PosForm::Geodetic | PosForm::Baseline | PosForm::Nmea, _) => {
            let d = solution.enu_deviations();
            let fields = geodetic_fields(
                &solution.position,
                options.angle_form,
                options.height,
                match options.angle_form {
                    PosAngleForm::Degrees => [ANGLE_WIDTH; 2],
                    PosAngleForm::DegreesMinutesSeconds => [DMS_DEGREES_WIDTH; 2],
                },
            );
            (
                fields,
                [d.north, d.east, d.up, d.north_east, d.east_up, d.up_north],
            )
        }
    }
}

/// The velocity and its six deviations in the axes of the position columns: XYZ, or
/// east, north, up of the base station for the baseline form, or else north, east, up at
/// the solution position. All zero for a solution without a velocity.
fn velocity_values(solution: &Solution, options: &PosOptions) -> [f64; 9] {
    let six = |a: [f64; 3], [d, e, f]: [f64; 3], [g, h, i]: [f64; 3]| {
        [a[0], a[1], a[2], d, e, f, g, h, i]
    };
    let values = match (options.form, options.base) {
        (PosForm::Ecef, _) => solution.velocity.map(|velocity| {
            let (axes, cross) = covariance_roots(&velocity.covariance);
            six(velocity.ecef, axes, cross)
        }),
        (PosForm::Baseline, Some(base)) => solution.velocity.map(|velocity| {
            let place = ecef_to_geodetic(&base);
            let enu = ecef_to_enu(&place, &EcefVector::from_raw(velocity.ecef));
            let covariance = covariance_to_enu(&place, &velocity.covariance);
            let (axes, cross) = covariance_roots(&covariance);
            six(enu.into_array(), axes, cross)
        }),
        // A writer of a baseline has a base station.
        (PosForm::Geodetic | PosForm::Baseline | PosForm::Nmea, _) => {
            let parts = solution
                .velocity_enu()
                .zip(solution.velocity_enu_deviations());
            parts.map(|([east, north, up], d)| {
                let cross = [d.north_east, d.east_up, d.up_north];
                six([north, east, up], [d.north, d.east, d.up], cross)
            })
        }
    };
    values.unwrap_or([0.0; 9])
}

/// The fields after the time of one solution line.
pub(super) fn values(solution: &Solution, options: &PosOptions) -> Vec<String> {
    let (mut fields, deviations) = position_and_deviations(solution, options);
    fields.push(format!("{:COUNT_WIDTH$}", solution.status.q()));
    fields.push(format!("{:COUNT_WIDTH$}", solution.satellites));
    fields.extend(deviations.map(|value| number(value, DEVIATION_WIDTH, DEVIATION_DECIMALS)));
    fields.push(number(solution.age.unwrap_or(0.0), AGE_WIDTH, AGE_DECIMALS));
    fields.push(number(
        solution.ratio.unwrap_or(0.0),
        RATIO_WIDTH,
        RATIO_DECIMALS,
    ));
    if options.velocity {
        let velocity = velocity_values(solution, options);
        let columns = velocity.into_iter().zip(VELOCITY_WIDTHS);
        fields.extend(columns.map(|(value, width)| number(value, width, VELOCITY_DECIMALS)));
    }
    fields
}

/// The position of the base station line. The form XYZ prints XYZ; the other forms print
/// latitude, longitude and height above the ellipsoid.
pub(super) fn base_fields(base: &EcefPosition, options: &PosOptions) -> Vec<String> {
    if options.form == PosForm::Ecef {
        return vector_fields(base.into_array());
    }
    let widths = match options.angle_form {
        PosAngleForm::Degrees => BASE_ANGLE_WIDTHS,
        PosAngleForm::DegreesMinutesSeconds => [BASE_DMS_LATITUDE_WIDTH, DMS_DEGREES_WIDTH],
    };
    geodetic_fields(base, options.angle_form, PosHeight::Ellipsoidal, widths)
}
