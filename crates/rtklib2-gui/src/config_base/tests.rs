use std::collections::HashMap;

use super::*;

/// The signed main part and fine part of a split value.
fn parts(id: KeyId, steps: i64) -> (i32, Option<i8>) {
    let values = split(id, steps);
    let main = values[0].1.bits() as u32 as i32;
    let fine = values.get(1).map(|(_, raw)| raw.bits() as u8 as i8);
    (main, fine)
}

#[test]
fn the_point_is_split_into_main_and_fine_part() {
    let lat = keys::TMODE_LAT.id;
    let lon = keys::TMODE_LON.id;
    let height = keys::TMODE_HEIGHT.id;
    // Expected by hand: main part and fine part of 100 steps (3.10.21.1).
    let cases = [
        (lat, "10.123456789", 101_234_567, 89),
        (lat, "-10.123456789", -101_234_567, -89),
        (lat, "-0.000000005", 0, -5),
        (height, "20.1234", 2012, 34),
        (height, "-0.0099", 0, -99),
        (lon, "180", 1_800_000_000, 0),
    ];
    for (id, typed, main, fine) in cases {
        let steps = parse(id, typed).unwrap();
        assert_eq!(parts(id, steps), (main, Some(fine)), "{typed}");
    }
}

#[test]
fn the_parts_give_the_same_text_again() {
    let edges = [
        (
            keys::TMODE_LAT.id,
            ["-90.000000000", "89.999999999", "-0.000000001"],
        ),
        (
            keys::TMODE_LON.id,
            ["-180.000000000", "179.999999999", "0.000000000"],
        ),
        (
            keys::TMODE_HEIGHT.id,
            ["-1000.0000", "10000.0000", "-0.0001"],
        ),
        (
            keys::TMODE_ECEF_X.id,
            ["-6388137.9999", "6388137.0001", "0.0000"],
        ),
    ];
    for (id, texts) in edges {
        for typed in texts {
            let values: HashMap<KeyId, RawValue> =
                split(id, parse(id, typed).unwrap()).into_iter().collect();
            let back = steps(id, |key| values.get(&key).copied()).unwrap();
            assert_eq!(text(id, back), typed);
        }
    }
}

#[test]
fn the_limits_of_a_field_are_named() {
    let error = |id: KeyInfo, typed| parse(id.id, typed).unwrap_err();
    assert_eq!(
        error(keys::TMODE_LAT, "90.000000001"),
        "From -90 to 90 deg."
    );
    assert_eq!(error(keys::TMODE_LON, "-181"), "From -180 to 180 deg.");
    assert_eq!(
        error(keys::TMODE_HEIGHT, "10000.0001"),
        "From -1000 to 10000 m."
    );
    assert_eq!(error(keys::TMODE_SVIN_MIN_DUR, "0"), ZERO_TEXT);
    assert_eq!(error(keys::TMODE_SVIN_ACC_LIMIT, "0"), ZERO_TEXT);
    assert_eq!(error(keys::TMODE_FIXED_POS_ACC, "0.00004"), ZERO_TEXT);
    assert_eq!(error(keys::TMODE_LAT, "1,5"), COMMA_TEXT);
    assert_eq!(error(keys::TMODE_LAT, "north"), NOT_A_NUMBER_TEXT);
    // A time and an accuracy are shown without trailing zeros.
    let acc = keys::TMODE_SVIN_ACC_LIMIT.id;
    assert_eq!(field_text(acc, SURVEY_ACCURACY), "5");
    assert_eq!(plain(acc, 200), "0.02 m");
    assert_eq!(plain(keys::TMODE_FIXED_POS_ACC.id, 200), "0.0200 m");
    assert_eq!(plain(keys::TMODE_SVIN_MIN_DUR.id, 0), "not set");
    assert_eq!(plain(keys::TMODE_LAT.id, 0), "0.000000000 deg");
}

/// A pair of `t_coord.c` (`utest1`): X, Y, Z in m and latitude,
/// longitude in degrees and height in m.
const ECEF: [f64; 3] = [-3.517_319_770_1e6, 4.131_667_916_1e6, -3.341_265_122_7e6];
const LLH: [f64; 3] = [-31.796_021_375, 130.407_999_17, 68.863_206_206];

fn close(found: [i64; 3], wanted: [f64; 3], scale: [f64; 3], within: [f64; 3]) {
    for axis in 0..3 {
        let off = found[axis] as f64 / scale[axis] - wanted[axis];
        assert!(off.abs() <= within[axis], "axis {axis} is off by {off}");
    }
}

#[test]
fn a_point_is_the_same_in_the_other_form() {
    let steps = |values: [f64; 3], scale: [f64; 3]| {
        [0, 1, 2].map(|axis| (values[axis] * scale[axis]).round() as i64)
    };
    let angles = [ANGLE_STEPS, ANGLE_STEPS, LENGTH_STEPS];
    let lengths = [LENGTH_STEPS; 3];
    let ecef = Point {
        form: Form::Ecef,
        value: steps(ECEF, lengths),
    };
    close(
        convert(ecef, Form::Llh).value,
        LLH,
        angles,
        [1e-8, 1e-8, 1e-4],
    );
    let llh = Point {
        form: Form::Llh,
        value: steps(LLH, angles),
    };
    // The longitude of the pair has 8 decimals: half of its last one is 0.6 mm.
    close(convert(llh, Form::Ecef).value, ECEF, lengths, [6e-4; 3]);
    let zeros = Point {
        form: Form::Llh,
        value: [0; 3],
    };
    assert_eq!(convert(zeros, Form::Ecef).value, [0; 3]);
}

#[test]
fn an_empty_point_and_a_wrong_height_are_errors() {
    let point = |form, value| Point { form, value };
    assert_eq!(point_error(point(Form::Llh, [0; 3])), Some(NO_POINT_TEXT));
    // 100 000 km from the center along X.
    let far = point(Form::Ecef, [1_000_000_000_000, 0, 0]);
    assert_eq!(point_error(far), Some(HEIGHT_TEXT));
    assert_eq!(point_error(point(Form::Llh, [0, 1, 0])), None);
}
