//! The PPP engine with the ionosphere estimated or from the broadcast model against stored
//! output of RTKLIB-EX (`testdata/reference/commands.txt`, section 77): the solution lines
//! and the status files.

mod common;
mod ppp_compare;
mod ppp_harness;

use crate::ppp_compare::compare;
use crate::ppp_harness::IONOSPHERE_RUNS;

#[test]
fn estimated_delays_agree_with_c() {
    for name in IONOSPHERE_RUNS {
        if name.starts_with("stec") || name.starts_with("made") {
            compare(name);
        }
    }
}

#[test]
fn the_broadcast_model_agrees_with_c() {
    for name in ["brdc1_str", "brdc3_str"] {
        compare(name);
    }
}
