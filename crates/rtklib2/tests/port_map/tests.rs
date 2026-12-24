use super::*;

fn row(status: &str) -> Row {
    Row {
        c_file: "src/x.c".into(),
        line: 1,
        function: "f".into(),
        area: "Area".into(),
        status: status.into(),
        ..Row::default()
    }
}

fn rules(r: &Row) -> Vec<String> {
    check_row_rules(r)
}

#[test]
fn wrap_keeps_width_and_indent() {
    let t = wrap("aaa bbb ccc ddd", 8, "- ", "  ");
    assert_eq!(t, "- aaa\n  bbb\n  ccc\n  ddd\n");
}

#[test]
fn row_rule_done() {
    let mut r = row(STATUS_DONE);
    assert!(!rules(&r).is_empty());
    r.rust = "a".into();
    r.check = "b".into();
    assert!(rules(&r).is_empty());
}

#[test]
fn row_rule_partly() {
    let mut r = row(STATUS_PARTLY);
    r.rust = "a".into();
    r.note = "x".into();
    assert!(!rules(&r).is_empty(), "no check and no words");
    r.note = format!("x; {NO_TEST_WORDS}");
    assert!(rules(&r).is_empty());
    r.note.clear();
    r.check = "b".into();
    assert!(!rules(&r).is_empty(), "empty note");
    r.note = "x".into();
    r.rust.clear();
    assert!(!rules(&r).is_empty(), "empty rust");
}

#[test]
fn row_rule_planned_new_out() {
    for s in [STATUS_PLANNED, STATUS_NEW] {
        let mut r = row(s);
        assert!(rules(&r).is_empty());
        r.rust = "a".into();
        assert!(!rules(&r).is_empty());
    }
    let mut r = row(STATUS_OUT);
    assert!(!rules(&r).is_empty(), "no note");
    r.note = "n".into();
    assert!(rules(&r).is_empty());
    r.rust = "a".into();
    assert!(!rules(&r).is_empty());
}

#[test]
fn row_rule_field_forms() {
    let mut r = row(STATUS_OUT);
    r.note = "n".into();
    r.area = "x".repeat(AREA_LENGTH_LIMIT + 1);
    assert!(!rules(&r).is_empty());
    r.area = "ok".into();
    r.status = "Maybe".into();
    assert!(!rules(&r).is_empty());
}

#[test]
fn item_and_test_definitions() {
    let text = "pub const fn alpha(x: u8) {}\n\n#[test]\n/// doc\nfn beta_test() {}\n\n#[test]\n#[ignore = \"x\"]\nfn local_gamma() {}\nstruct Delta;\n";
    assert_eq!(count_definitions(text, "alpha"), 1);
    assert_eq!(count_definitions(text, "Delta"), 1);
    assert_eq!(count_definitions(text, "alph"), 0);
    assert_eq!(count_definitions(text, "gamma"), 0);
    assert_eq!(test_attributes(text, "beta_test"), Some(false));
    assert_eq!(test_attributes(text, "local_gamma"), Some(true));
    assert_eq!(test_attributes(text, "alpha"), None);
}

#[test]
fn definition_search_reads_only_code() {
    // False: a doc comment, a comment, a string and a trailing comment.
    for line in [
        "//! The C type obsd_t",
        "// fn x(",
        "let s = \"fn x(\";",
        "let a = 1; // fn x(",
    ] {
        assert_eq!(count_definitions(line, "x"), 0, "{line}");
        assert!(!is_fn_definition(line, "x"), "{line}");
    }
    assert_eq!(count_definitions("//! The C type obsd_t", "obsd_t"), 0);
    // True: qualifiers and indentation.
    for line in [
        "pub(crate) fn x(a: u8) {}",
        "    fn x() {}",
        "pub(in crate::a) const unsafe fn x() {}",
        "pub async fn x<T>() {}",
    ] {
        assert_eq!(count_definitions(line, "x"), 1, "{line}");
        assert!(is_fn_definition(line, "x"), "{line}");
    }
    // An item `const x` is a definition of the const; `const` before `fn` is a qualifier.
    assert_eq!(count_definitions("pub const x: u8 = 1;", "x"), 1);
    // Two definitions of one name count 2.
    assert_eq!(count_definitions("fn sub() {}\nfn sub() {}\n", "sub"), 2);
}

#[test]
fn test_search_ignores_comments() {
    let only_comment = "#[test]\n// fn x() {}\nfn y() {}\n";
    assert_eq!(test_attributes(only_comment, "x"), None);
    assert_eq!(
        test_attributes("#[test]\n// c\nfn x() {}\n", "x"),
        Some(false)
    );
}

#[test]
fn paths_must_be_clean() {
    for bad in [
        "crates/rtklib2-core/src/../src/time.rs",
        "crates/rtklib2-core/./src/time.rs",
        "crates/rtklib2-core//src/time.rs",
        "crates\\rtklib2-core\\src\\time.rs",
    ] {
        assert!(!path_is_clean(bad), "{bad}");
        assert!(library_path_parts(bad).is_none(), "{bad}");
    }
    assert_eq!(
        library_path_parts("crates/rtklib2-core/src/time.rs"),
        Some(("rtklib2-core", "src"))
    );
}

#[test]
fn entry_checks_on_the_workspace() {
    let mut src = Sources::new(root());
    let ok = "crates/rtklib2-core/src/time.rs::adjust_week";
    assert_eq!(check_rust_entry(&mut src, "id", ok), None);
    let missing = "crates/rtklib2-core/src/time.rs::no_such_item";
    assert!(
        check_rust_entry(&mut src, "id", missing)
            .unwrap()
            .starts_with("PM-D6")
    );
    let gui = "crates/rtklib2-gui/src/main.rs::main";
    assert!(
        check_rust_entry(&mut src, "id", gui)
            .unwrap()
            .starts_with("PM-D6")
    );
    let this = "crates/rtklib2/tests/port_map/tests.rs::paths_must_be_clean";
    assert_eq!(check_test_entry(&mut src, "id", this), None);
    let bad = "crates/rtklib2/tests/port_map.rs::wrap";
    assert!(
        check_test_entry(&mut src, "id", bad)
            .unwrap()
            .starts_with("PM-D7")
    );
}

#[test]
fn data_rules_on_made_up_text() {
    let head = HEADER.join("\t");
    assert!(parse_rows(&format!("{head}\n\n")).is_err(), "empty line");
    assert!(parse_rows(&format!("{head}\r\n")).is_err(), "CR");
    assert!(parse_rows(&head).is_err(), "no final LF");
    assert!(
        parse_rows(&format!("{head}\na\tb\n")).is_err(),
        "field count"
    );
    let one = format!("{head}\nsrc/a.c\t1\tf\tA\tOut\t\t\tn\t\n");
    assert_eq!(parse_rows(&one).unwrap().len(), 1);
    let rows = parse_rows(&format!(
        "{head}\nsrc/b.c\t1\tf\tA\tOut\t\t\tn\t\nsrc/a.c\t1\tf\tA\tOut\t\t\tn\t\n"
    ))
    .unwrap();
    assert!(check_table(&rows).iter().any(|m| m.contains("not sorted")));
}

/// A row that names one item of each file of `paths`.
fn rust_row(paths: &[&str]) -> Row {
    let mut r = row(STATUS_DONE);
    r.rust = paths
        .iter()
        .map(|p| format!("{p}::f"))
        .collect::<Vec<_>>()
        .join(" ");
    r
}

/// The messages of PM-D13 for `rows` when the file `a.rs` holds `text`.
fn license_messages(rows: &[Row], text: &str) -> Vec<String> {
    let mut src = Sources::new(PathBuf::new());
    src.cache.insert("a.rs".into(), Some(text.into()));
    check_license_words(rows, &mut src)
}

#[test]
fn license_words_at_the_file_start() {
    let plain = [rust_row(&["a.rs"])];
    let mut second = [rust_row(&["a.rs"])];
    second[0].c_file = SECOND_NOTICE_C_FILES[0].into();
    let one_line = format!("// {LICENSE_WORDS}\n\n//! Doc.\n");
    let broken = |words: &str, at: &str| {
        let changed = words.replacen(&format!("{at} "), &format!("{at}\n// "), 1);
        assert_ne!(changed, words, "{at}");
        format!("// {changed}\n\n//! Doc.\n")
    };
    let accept = [
        one_line.clone(),
        broken(LICENSE_WORDS, "T. Takasu."),
        broken(LICENSE_WORDS, "BSD"),
        broken(LICENSE_WORDS, "2-Clause"),
        format!("// {LICENSE_WORDS}\n//! Doc.\n"),
    ];
    for text in accept {
        assert!(license_messages(&plain, &text).is_empty(), "{text:?}");
    }
    let refuse = [
        String::new(),
        "//! Doc.\n".into(),
        format!("//! Doc.\n\n// {LICENSE_WORDS}\n"),
        format!("//! {LICENSE_WORDS}\n"),
        one_line.replace("2007-2020", "2007-2021"),
        "// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.\n".into(),
        format!("// {LICENSE_WORDS} More.\n"),
        format!("// {SECOND_NOTICE_WORDS}\n"),
    ];
    for text in refuse {
        assert_eq!(license_messages(&plain, &text).len(), 1, "{text:?}");
    }
    let both = broken(SECOND_NOTICE_WORDS, "T. Takasu.");
    assert!(license_messages(&second, &both).is_empty());
    assert_eq!(license_messages(&second, &one_line).len(), 1);
    // One row of a file with the second notice is enough to ask for it.
    let mixed = [plain[0].clone(), second[0].clone()];
    assert!(license_messages(&mixed, &both).is_empty());
    assert_eq!(license_messages(&mixed, &one_line).len(), 1);
}

#[test]
fn license_message_per_file_of_column_rust() {
    let twice = [rust_row(&["a.rs"]), rust_row(&["a.rs", "a.rs"])];
    let found = license_messages(&twice, "//! Doc.\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("PM-D13 a.rs: "), "{found:?}");
    let mut check_only = row(STATUS_DONE);
    check_only.check = "a.rs::t".into();
    assert!(license_messages(&[check_only], "//! Doc.\n").is_empty());
}

/// A README text of PM-R1 form: a start, the Status heading, an empty line, the block,
/// one empty line and the next heading.
fn readme_of_form() -> String {
    format!(
        "1\n2\n{README_STATUS_HEADING}\n\n{README_BEGIN}\n{README_OPEN_START}old\n{README_END}\n\n{README_NEXT_HEADING}\n"
    )
}

#[test]
fn block_replace_needs_markers_in_status() {
    let ok = readme_of_form();
    let new = replace_block(&ok, "new\n").unwrap();
    assert!(new.contains(&format!("{README_BEGIN}\nnew\n{README_END}\n")));
    assert!(replace_block("# T\n", "x").is_err());
    let outside = format!("# T\n\n## Status\n\n## Next\n{README_BEGIN}\n{README_END}\n");
    assert!(replace_block(&outside, "x").is_err());
}

#[test]
fn block_lines_of_pm_r1_are_checked() {
    let ok = readme_of_form();
    assert!(check_block_lines(&ok).is_ok());
    // The Status heading may stand on any line.
    assert!(check_block_lines(&format!("3\n4\n5\n{ok}")).is_ok());
    // A second Status heading, and none.
    assert!(check_block_lines(&format!("{README_STATUS_HEADING}\n{ok}")).is_err());
    let none = ok.replacen(README_STATUS_HEADING, "## State", 1);
    assert!(check_block_lines(&none).is_err());
    // Text in place of the empty line after the heading.
    let a = ok.replacen("\n\n<!--", "\nx\n<!--", 1);
    assert!(check_block_lines(&a).is_err());
    // Text between the heading and the begin marker.
    let b = ok.replacen("\n\n<!--", "\n\nx\n<!--", 1);
    assert!(check_block_lines(&b).is_err());
    // No empty line after the end marker.
    let c = ok.replacen(&format!("{README_END}\n\n"), &format!("{README_END}\n"), 1);
    assert!(check_block_lines(&c).is_err());
    // Two empty lines after the end marker.
    let d = ok.replacen(
        &format!("{README_END}\n\n"),
        &format!("{README_END}\n\n\n"),
        1,
    );
    assert!(check_block_lines(&d).is_err());
    // The line after the begin marker does not start the open paragraph.
    let e = ok.replacen(README_OPEN_START, "Other text ", 1);
    assert!(check_block_lines(&e).is_err());
}

#[test]
fn split_cells_on_seven_value_sets() {
    // Seven value sets of the split of the squares of a bar.
    let cases: [([u32; 3], [usize; 3]); 7] = [
        ([50, 35, 249], [2, 1, 7]),
        ([1, 0, 53], [1, 0, 9]),
        ([1, 1, 1], [4, 3, 3]),
        ([1, 10, 10], [1, 5, 4]),
        ([0, 0, 1], [0, 0, 10]),
        ([1, 1, 30], [1, 1, 8]),
        ([22, 3, 6], [7, 1, 2]),
    ];
    for (c, want) in cases {
        assert_eq!(split_cells(c), want, "{c:?}");
        assert_eq!(split_cells(c).iter().sum::<usize>(), BAR_CELLS, "{c:?}");
    }
    assert_eq!(split_cells([0, 0, 0]), [0, 0, 0]);
}

#[test]
fn table_row_text_for_made_up_counts() {
    let c = Counts {
        ported: 50,
        partly: 35,
        not_yet: 249,
    };
    let line = table_row("**All**", &c);
    let want = format!(
        "| **All** | {}{}{}{}{}{}{}{}{}{} | 50 | 35 | 249 | 334 |",
        SQUARE_PORTED,
        SQUARE_PORTED,
        SQUARE_PARTLY,
        SQUARE_NOT_YET,
        SQUARE_NOT_YET,
        SQUARE_NOT_YET,
        SQUARE_NOT_YET,
        SQUARE_NOT_YET,
        SQUARE_NOT_YET,
        SQUARE_NOT_YET
    );
    assert_eq!(line, want);
}

#[test]
fn area_without_public_rows_has_no_row() {
    let mut areas = BTreeMap::new();
    areas.insert("Beta".to_string(), Counts::default());
    areas.insert(
        "Alpha".to_string(),
        Counts {
            ported: 1,
            partly: 0,
            not_yet: 1,
        },
    );
    let whole = Counts {
        ported: 1,
        partly: 0,
        not_yet: 1,
    };
    let lines = table_lines(&whole, &areas);
    assert_eq!(lines.len(), 4, "head, align, all, one area");
    assert!(lines[3].starts_with("| Alpha |"));
    assert!(!lines.iter().any(|l| l.contains("Beta")));
}

fn api_row(c_file: &str, function: &str, api: &str) -> Row {
    Row {
        c_file: c_file.into(),
        line: 1,
        function: function.into(),
        area: "Area".into(),
        status: STATUS_OUT.into(),
        note: "n".into(),
        api: api.into(),
        ..Row::default()
    }
}

fn public_rows(n: usize) -> Vec<Row> {
    (0..n)
        .map(|i| api_row("src/x.c", &format!("f{i}"), API_YES))
        .collect()
}

#[test]
fn api_rules_on_four_planted_texts() {
    assert!(check_api(&public_rows(PUBLIC_API_ROWS)).is_empty());
    // `api` is not `yes` or empty.
    let mut a = public_rows(PUBLIC_API_ROWS);
    a[0].api = "no".into();
    assert!(check_api(&a).iter().any(|m| m.starts_with("PM-D11")));
    // `yes` on a row of a file outside `src/`.
    let mut b = public_rows(PUBLIC_API_ROWS);
    b[0].c_file = "app/x.c".into();
    assert!(check_api(&b).iter().any(|m| m.starts_with("PM-D11")));
    // Two public rows with one function name.
    let mut c = public_rows(PUBLIC_API_ROWS);
    c[1].function = c[0].function.clone();
    assert!(check_api(&c).iter().any(|m| m.starts_with("PM-D11")));
    // One public row too few.
    let d = public_rows(PUBLIC_API_ROWS - 1);
    assert!(check_api(&d).iter().any(|m| m.starts_with("PM-D11")));
}

#[test]
fn open_text_and_characters_are_checked() {
    let ok = "one\n\ntwo\n\n| a |\n\n<details>\n";
    assert!(check_open_text(ok).is_empty());
    let long = format!("{}\n\n<details>\n", "x".repeat(README_WRAP + 1));
    assert!(!check_open_text(&long).is_empty());
    let many = "1\n2\n3\n4\n5\n<details>\n";
    assert!(!check_open_text(many).is_empty());
    let readme = format!("a\n{README_BEGIN}\n{SQUARE_PORTED}\n{README_END}\nb\n");
    assert!(check_characters(&readme).is_empty());
    let outside = format!("{SQUARE_PORTED}\n{README_BEGIN}\n{README_END}\n");
    assert!(!check_characters(&outside).is_empty());
    let accent = '\u{00E9}';
    let other = format!("{README_BEGIN}\n{accent}\n{README_END}\n");
    assert!(!check_characters(&other).is_empty());
}

fn out_row(function: &str, public: bool, note: &str) -> Row {
    let mut r = api_row("src/x.c", function, if public { API_YES } else { "" });
    r.note = note.into();
    r
}

/// Base rows that satisfy PM-D12: `LEFT_OUT_ROWS` left-out rows, one waiting row, one
/// non-public `Out` row.
fn left_out_base() -> Vec<Row> {
    let mut rows: Vec<Row> = (0..LEFT_OUT_ROWS)
        .map(|i| out_row(&format!("f{i}"), true, "stub in C: n"))
        .collect();
    rows.push(out_row("wait", true, "n"));
    rows.push(out_row("hidden", false, "n"));
    rows
}

fn only_d12(bad: &[String]) -> bool {
    !bad.is_empty() && bad.iter().all(|m| m.starts_with("PM-D12 "))
}

#[test]
fn left_out_rules_on_planted_rows() {
    assert!(check_left_out(&left_out_base()).is_empty());
    // (a) a class start on a row that is not `Out`.
    let mut a = left_out_base();
    let mut new_row = out_row("late", false, "dead code in C: n");
    new_row.status = STATUS_NEW.into();
    a.push(new_row);
    assert!(only_d12(&check_left_out(&a)));
    // (b) one left-out row fewer.
    let mut b = left_out_base();
    b.remove(0);
    assert!(only_d12(&check_left_out(&b)));
    // One note start in other case is no class.
    let mut c = left_out_base();
    c[0].note = "Stub in C: n".into();
    assert!(only_d12(&check_left_out(&c)));
}

#[test]
fn counted_and_left_out_rows() {
    let mut done = out_row("a", true, "x");
    done.status = STATUS_DONE.into();
    assert!(done.is_counted() && !done.is_left_out());
    let left_out_note = out_row("b", true, "replaced by Rust means: x");
    assert!(left_out_note.is_left_out() && !left_out_note.is_counted());
    let waiting = out_row("c", true, "x");
    assert!(waiting.is_counted() && !waiting.is_left_out());
    let hidden = out_row("d", false, "stub in C: x");
    assert!(!hidden.is_counted() && !hidden.is_left_out());
    let mut new = out_row("e", true, "x");
    new.status = STATUS_NEW.into();
    assert!(new.is_counted());
}

#[test]
fn block_of_made_up_rows() {
    let mut alpha = out_row("a", true, "x");
    alpha.status = STATUS_DONE.into();
    alpha.area = "Alpha".into();
    let mut beta = out_row("b", true, "stub in C: x");
    beta.area = "Beta".into();
    let mut gamma = out_row("c", false, "x");
    gamma.area = "Gamma".into();
    let block = readme_block(&[alpha, beta, gamma]);
    let all = table_row(
        TABLE_ALL_NAME,
        &Counts {
            ported: 1,
            partly: 0,
            not_yet: 0,
        },
    );
    assert!(block.lines().any(|l| l == all));
    let count = format!(
        "{} 1 ported, 0 partly, 0 not yet.",
        SQUARE_PORTED.to_string().repeat(BAR_CELLS)
    );
    let fold = format!("\n\n{count}\n\n{README_DETAILS_OPEN}\n{README_TABLE_SUMMARY}\n\n");
    assert!(block.contains(&fold), "{block}");
    let close = format!("{README_DETAILS_CLOSE}\n{README_DETAILS_CLOSE}\n");
    assert!(block.ends_with(&close), "{block}");
    assert!(block.lines().any(|l| l.starts_with("| Alpha |")));
    assert!(!block.lines().any(|l| l.starts_with("| Beta |")));
    assert!(!block.lines().any(|l| l.starts_with("| Gamma |")));
    let joined = block.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(joined.contains("1 of 2 functions"));
    assert!(joined.contains("Left out 1:"));
    assert!(joined.contains("shows the 1 of 3 areas"));
}
