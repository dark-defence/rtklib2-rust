//! Tests of the harness functions.
//!
//! The expected values are the list of UBX types of
//! `rtklib2_formats::ubx::message_name`, not the list of the harness.

use rtklib2_formats::ubx::message_name;

use super::*;

#[test]
fn ubx_rows_are_the_types_of_the_library() {
    for class in 0..=u8::MAX {
        for id in 0..=u8::MAX {
            assert_eq!(
                UBX_ROWS.contains(&(class, id)),
                message_name(class, id).is_some(),
                "class {class:#04x}, id {id:#04x}"
            );
        }
    }
}
