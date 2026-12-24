//! Tests of the limits of XML. The tests build each text by themselves; the counts that
//! pass and fail are the limits of the module, one below the other.

use super::*;

const DEEPER: &str = "The KML file is nested deeper than 64 levels.";
const TOO_MANY: &str = "The KML file has too many elements.";
const LONG_ADDRESS: &str = "The KML file has a namespace address that is too long.";
const DTD: &str = "The KML file has a document type (DTD), which the program does not read.";

fn checked(text: &str) -> Result<(), Failure> {
    check(text, &Progress::default())
}

fn refused(text: &str) -> String {
    match checked(text) {
        Err(Failure::Message(text)) => text,
        other => panic!("not refused: {other:?}"),
    }
}

/// `levels` elements one inside the other, each opened by `start`.
fn nested(start: &str, end: &str, levels: usize) -> String {
    start.repeat(levels) + &end.repeat(levels)
}

#[test]
fn elements_may_nest_64_deep() {
    assert_eq!(checked(&nested("<a>", "</a>", 64)), Ok(()));
    assert_eq!(refused(&nested("<a>", "</a>", 65)), DEEPER);
    // An empty element is a level too.
    let inner = |levels| "<a>".repeat(levels) + "<b/>" + &"</a>".repeat(levels);
    assert_eq!(checked(&inner(63)), Ok(()));
    assert_eq!(refused(&inner(64)), DEEPER);
    // Elements side by side are on one level.
    assert_eq!(checked(&"<a></a><a/>".repeat(100)), Ok(()));
}

#[test]
fn comments_sections_and_instructions_hold_no_elements() {
    let inside = "<div>".repeat(65) + &" xmlns=".repeat(2_000);
    for text in [
        format!("<a><![CDATA[{inside}]]></a>"),
        format!("<a><!--{inside}--></a>"),
        format!("<a><?php {inside}?></a>"),
    ] {
        assert_eq!(checked(&text), Ok(()), "{}", &text[..12]);
    }
    // The skip ends where the section ends.
    let behind = format!("<![CDATA[x]]>{}", "<a>".repeat(65));
    assert_eq!(refused(&behind), DEEPER);
}

#[test]
fn a_quoted_value_does_not_end_a_tag() {
    let tag = r#"<a b=">" c='/>'>"#;
    assert_eq!(checked(&nested(tag, "</a>", 64)), Ok(()));
    assert_eq!(refused(&nested(tag, "</a>", 65)), DEEPER);
    // A `/` at the end of a value does not make the element empty.
    assert_eq!(refused(&"<a b='/'>".repeat(65)), DEEPER);
}

#[test]
fn namespaces_and_attributes_are_limited() {
    let declared = |count: usize| {
        "<a xmlns='u'/>".repeat(count / 2) + &"<a xmlns:p = \"u\"/>".repeat(count - count / 2)
    };
    assert_eq!(checked(&declared(1_000)), Ok(()));
    assert_eq!(refused(&declared(1_001)), TOO_MANY);
    // Names that only look alike are no declarations.
    assert_eq!(
        checked(&"<a xmlnsa='u' a:xmlns='u'/>".repeat(1_001)),
        Ok(())
    );

    let many = |count: usize| {
        let list: String = (0..count).map(|n| format!(" a{n}='v'")).collect();
        format!("<a{list}/>")
    };
    assert_eq!(checked(&many(100).repeat(2)), Ok(()));
    assert_eq!(refused(&many(101)), TOO_MANY);
}

#[test]
fn a_namespace_address_has_at_most_200_bytes() {
    for name in ["xmlns", "xmlns:p"] {
        let declared = |bytes| format!("<a {name} = '{}'/>", "u".repeat(bytes));
        assert_eq!(checked(&declared(200)), Ok(()), "{name}");
        assert_eq!(refused(&declared(201)), LONG_ADDRESS, "{name}");
    }
    // Another attribute may be longer.
    assert_eq!(checked(&format!("<a b='{}'/>", "u".repeat(201))), Ok(()));
}

#[test]
fn declarations_times_marks_have_a_limit() {
    // 10 elements with 100 declarations each: 1,010 marks.
    // The rest are elements with one mark, so 400,000 marks give
    // a product of 400,000,000.
    let list: String = (0..100).map(|n| format!(" xmlns:p{n}='u'")).collect();
    let mut text = format!("<a{list}>").repeat(10);
    text += &"<b/>".repeat(400_000 - 1_010);
    assert_eq!(checked(&text), Ok(()));
    text += "<b/>";
    assert_eq!(refused(&text), TOO_MANY);
}

#[test]
fn the_bytes_that_reserve_memory_are_limited() {
    let mut text = "<a/>".repeat(4_000_000);
    assert_eq!(checked(&text), Ok(()));
    text.push('=');
    assert_eq!(refused(&text), TOO_MANY);
    // They count inside a section and a comment as well.
    for (start, end) in [("<![CDATA[", "]]>"), ("<!--", "-->")] {
        let inside = format!("{start}{}{end}", "=".repeat(4_000_000));
        assert_eq!(refused(&inside), TOO_MANY, "{start}");
    }
}

#[test]
fn a_document_type_is_refused() {
    let text = "<!DOCTYPE kml [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;&a;\">]><kml>&b;</kml>";
    assert_eq!(refused(text), DTD);
    assert_eq!(refused("<kml><!ELEMENT a></kml>"), DTD);
}

#[test]
fn a_text_that_ends_inside_markup_passes() {
    for text in [
        "<kml",
        "<a b=\"",
        "<a b='x",
        "<a b=",
        "</a",
        "<![CDATA[x",
        "<!-- x",
        "<?x",
        "<",
        "",
    ] {
        assert_eq!(checked(text), Ok(()), "{text}");
    }
    // Each text cut at every place.
    let whole = "<?x?><a xmlns='u' b=\">\"><!--c--><![CDATA[d]]></a>";
    for length in 0..whole.len() {
        let cut = &whole[..length];
        let result = checked(cut);
        assert!(
            result == Ok(()) || result == Err(Failure::Message(DTD.to_owned())),
            "{cut}"
        );
    }
}

#[test]
fn work_that_is_told_to_stop_is_cancelled() {
    let progress = Progress::default();
    progress.cancel();
    assert_eq!(check("<a/>", &progress), Err(Failure::Cancelled));
}
