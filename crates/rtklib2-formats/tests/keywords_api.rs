//! Builds `KeywordValues` from outside the crate (rule E12): `default()`, then fields.

use rtklib2_formats::keywords::{KeywordValues, replace_keywords};

#[test]
fn build_with_default_and_set_fields() -> Result<(), rtklib2_formats::Error> {
    let mut values = KeywordValues::default();
    // `t_misc.c` `utest2`: line 52 gives the names, line 49 the path, line 80 the text.
    values.rover = "RRRRRRRR".to_string();
    values.base = "BBBBBBBB".to_string();
    let text = replace_keywords("rover %r %r base %b %b", &values)?;
    assert_eq!(text, "rover RRRRRRRR RRRRRRRR base BBBBBBBB BBBBBBBB");
    Ok(())
}
