//! Unit tests of [`find_station`] on made-up text. The expected values come from the rules
//! of the module documentation and from the WGS84 formula of [`geodetic_to_ecef`].

use super::*;

fn at(latitude: f64, longitude: f64, height: f64) -> Option<EcefPosition> {
    let radians = [latitude.to_radians(), longitude.to_radians(), height];
    Some(geodetic_to_ecef(&Geodetic::from_raw(radians)))
}

fn find(text: &str, name: &str) -> Option<EcefPosition> {
    match find_station(text.as_bytes(), name) {
        Ok(position) => position,
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn whole_name_wins_over_the_longest_start() {
    let list = "1 2 3 STATION\n4 5 6 STATIO\n7 8 9 StatioN7\n";
    // The whole name wins over an earlier longer start, without case.
    assert_eq!(find(list, "statio"), at(4.0, 5.0, 6.0));
    // The longest start, not the first one; of two of the same length the first.
    assert_eq!(find(list, "STATION7X"), at(7.0, 8.0, 9.0));
    let equal = "1 2 3 ABCDE\n4 5 6 ABCDF\n";
    assert_eq!(find(equal, "ABCD"), at(1.0, 2.0, 3.0));
    // The name of the line can be the shorter one, but one of the two must end.
    assert_eq!(find("1 2 3 ABCD\n", "abcdEFG"), at(1.0, 2.0, 3.0));
    assert_eq!(find("1 2 3 ABCDXX\n", "ABCDEF"), None);
}

#[test]
fn a_start_needs_four_characters() {
    let list = "1 2 3 ABCD\n";
    assert_eq!(find(list, "ABCx"), None);
    assert_eq!(find(list, "ABC"), None);
    assert_eq!(find(list, "ABCDE"), at(1.0, 2.0, 3.0));
    assert_eq!(find(list, ""), None);
}

#[test]
fn comments_line_ends_and_words() {
    let list = "% 1 2 3 BASE\n1 2 nan BASE\n1 2 BASE\n4 5 6 % BASE\n\
                7 8 9 BASE more words\r\n";
    assert_eq!(find(list, "BASE"), at(7.0, 8.0, 9.0));
    assert_eq!(find("1 2 3 BASE%x\n", "BASE"), at(1.0, 2.0, 3.0));
    assert_eq!(find("1 2 3 BASE\r\n", "BASE"), at(1.0, 2.0, 3.0));
}

#[test]
fn a_line_above_the_limit_is_left_out() {
    let line = |length: usize| format!("{:<length$}\n", "1 2 3 BASE");
    assert_eq!(find(&line(LINE_LIMIT), "BASE"), at(1.0, 2.0, 3.0));
    let text = line(LINE_LIMIT + 1) + "4 5 6 BASE\n";
    assert_eq!(find(&text, "BASE"), at(4.0, 5.0, 6.0));
}

#[test]
fn angles_of_a_list() {
    assert_eq!(find("1 200 3 BASE\n", "BASE"), at(1.0, 200.0, 3.0));
    // A whole name with a wrong latitude ends the search; a wrong start is passed over.
    let whole = "1 2 3 BASE1\n95 2 3 BASE\n4 5 6 BASE\n";
    assert_eq!(find(whole, "BASE"), None);
    let start = "95 2 3 BASE1234\n4 5 6 BASE12\n";
    assert_eq!(find(start, "BASE12345"), at(4.0, 5.0, 6.0));
}

/// A line of the block of the estimates, 80 columns, with the value in columns 48 to 68.
fn estimate(kind: &str, code: &str, value: &str) -> String {
    format!(
        " {:>5} {kind:<6} {code:<4} {:>2} {:>4} 26:300:00000 {:<4} 2 {value:>21} {:<11}\n",
        1, "A", 1, "m", ".001"
    )
}

/// A SINEX file with the given lines in its block of estimates.
fn sinex(lines: &[String]) -> String {
    let body = lines.concat();
    format!("%=SNX 2.02\n+SOLUTION/ESTIMATE\n*INDEX TYPE__\n{body}-SOLUTION/ESTIMATE\n")
}

fn xyz(code: &str, x: &str) -> [String; 3] {
    [("STAX", x), ("STAY", "2.5"), ("STAZ", "-3.0D+01")]
        .map(|(kind, value)| estimate(kind, code, value))
}

const VALUES: [f64; 3] = [1.5, 2.5, -30.0];

#[test]
fn only_the_block_of_the_estimates_is_read() {
    let apriori = format!(
        "+SOLUTION/APRIORI\n{}-SOLUTION/APRIORI\n",
        xyz("BASE", "9.0").concat()
    );
    let file = sinex(&xyz("BASE", "1.5")).replacen('\n', &format!("\n{apriori}"), 1);
    assert_eq!(find(&file, "base"), Some(EcefPosition::from_raw(VALUES)));
    // No block, and no first line: nothing.
    assert_eq!(find(&format!("%=SNX 2.02\n{apriori}"), "BASE"), None);
    let headless = sinex(&xyz("BASE", "1.5"));
    assert_eq!(
        find(&headless.replacen("%=SNX 2.02\n", "", 1), "BASE"),
        None
    );
    // A start of a list before the first line does not count.
    assert_eq!(find(&format!("1 2 3 ABCD1\n{headless}"), "ABCD12"), None);
}

#[test]
fn estimates_of_one_site_with_numbers() {
    let expected = Some(EcefPosition::from_raw(VALUES));
    // Another site, a comment and a line of its own site with another name.
    let mut lines = xyz("BASE", "1.5").to_vec();
    lines.insert(0, format!("*{}", &estimate("STAX", "BASE", "7.0")[1..]));
    lines.insert(1, estimate("STAX", "OTHR", "7.0"));
    assert_eq!(find(&sinex(&lines), "BASE1234"), expected);
    assert_eq!(find(&sinex(&lines), "BAS"), None);
    // A later line replaces the value while a kind is missing.
    lines.insert(0, estimate("STAX", "BASE", "7.0"));
    assert_eq!(find(&sinex(&lines), "BASE"), expected);
    // One kind is missing: by a value without number, a short line or no line at all.
    let [x, y, z] = xyz("BASE", "1.5");
    let short = format!("{}\n", &x[..ESTIMATE_LINE_MIN - 1]);
    for first in [estimate("STAX", "BASE", "abc"), short, String::new()] {
        assert_eq!(find(&sinex(&[first, y.clone(), z.clone()]), "BASE"), None);
    }
    // The shortest line that is read ends inside the value: it holds "1." of "1.5".
    let cut = format!("{}\n", &x[..ESTIMATE_LINE_MIN]);
    let shortened = EcefPosition::from_raw([1.0, 2.5, -30.0]);
    assert_eq!(find(&sinex(&[cut, y, z]), "BASE"), Some(shortened));
}

#[test]
fn sinex_mark_and_exponent() {
    // Four characters of the first line are compared.
    let file = sinex(&xyz("BASE", "1.5")).replacen("%=SNX", "%=SNY", 1);
    assert_eq!(find(&file, "BASE"), Some(EcefPosition::from_raw(VALUES)));
    // `D` and `d` stand for `E`.
    let exponents = sinex(&xyz("BASE", "1.5d+00"));
    assert_eq!(
        find(&exponents, "BASE"),
        Some(EcefPosition::from_raw(VALUES))
    );
}
