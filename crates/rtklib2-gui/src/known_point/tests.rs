//! Made-up places. The latitudes and longitudes have digits that no other text of the
//! program has.

use super::*;

fn typed(height_m: Option<f64>) -> KnownPoint {
    KnownPoint {
        place: TypedPlace {
            latitude_deg: 12.345_678_9,
            longitude_deg: 98.765_432_1,
            height_m,
        },
        source: Source::Typed,
    }
}

#[test]
fn a_field_takes_a_number_of_its_range_and_the_height_can_be_empty() {
    let fields = |a: &str, b: &str, c: &str| [a, b, c].map(str::to_owned);
    let good = fields(" 90 ", "-180", "");
    let place = read(&good).expect("a place");
    assert_eq!((place.latitude_deg, place.height_m), (90.0, None));
    assert_eq!(
        read(&fields("1", "2", "3")).expect("a place").height_m,
        Some(3.0)
    );
    for (bad, field) in [
        ("91", 0),
        ("abc", 0),
        ("", 0),
        ("NaN", 0),
        ("181", 1),
        ("", 1),
    ] {
        let mut texts = fields("1", "2", "3");
        texts[field] = bad.to_owned();
        assert!(read(&texts).is_none(), "{bad:?}");
        let why = wrong(&texts, field).expect("a text");
        assert!(why.starts_with(FIELD_NAMES[field]), "{why}");
    }
    for bad in ["x", "100001", "inf"] {
        let texts = fields("1", "2", bad);
        assert!(read(&texts).is_none(), "{bad}");
        assert!(wrong(&texts, 2).expect("a text").starts_with("Height (m)"));
    }
}

#[test]
fn a_debug_text_has_the_source_and_no_number_or_name() {
    let mut point = typed(Some(4321.5));
    for source in [
        Source::Typed,
        Source::Picked,
        Source::Place(Some("secretplace".into())),
        Source::Base("secretfile".to_owned()),
    ] {
        point.source = source;
        let text = format!("{point:?}");
        // The point holds what its debug text leaves out.
        let held = texts(&point.place).join(" ") + point.label();
        assert!(held.contains("12.345") && held.contains("4321"), "{held}");
        for part in ["12.345", "98.765", "4321", "secret"] {
            assert!(!text.contains(part), "{text}");
        }
    }
}
