//! Tests of the list of files on the stored output of RTKLIB-EX in
//! `testdata/reference/`. The counts of points are the solution lines of each file.

use super::*;

#[test]
fn the_shares_of_the_kinds_of_a_file() {
    assert_eq!(shares([863_999, 0, 0, 0, 1]), "fix 100 %, other < 1 %");
    assert_eq!(shares([1, 0, 0, 199, 0]), "single 100 %, fix < 1 %");
    assert_eq!(shares([0, 0, 2, 2, 0]), "corrected 50 %, single 50 %");
}
