//! The expected texts are made by hand from the C format strings of the status lines and
//! the `printf` rules of C11 (7.21.6.1).

use super::*;

const STAMP: Stamp = Stamp {
    week: 2442,
    tow: 172_800.0,
    status: 5,
};

#[test]
fn a_position_line_has_four_decimals() {
    let mut text = String::new();
    let float = [-3_978_242.34, 3_382_841.2, 0.000_05];
    position_line(&mut text, STAMP, float, [0.0; 3]);
    assert_eq!(
        text,
        "$POS,2442,172800.000,5,-3978242.3400,3382841.2000,0.0001,0.0000,0.0000,0.0000\n"
    );
}

#[test]
fn a_value_that_is_not_finite_is_printed() {
    let mut text = String::new();
    let float = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    position_line(&mut text, STAMP, float, [0.0; 3]);
    assert!(
        text.starts_with("$POS,2442,172800.000,5,NaN,inf,-inf,"),
        "{text}"
    );
}
