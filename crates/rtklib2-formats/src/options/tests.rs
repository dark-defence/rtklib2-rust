use super::OptionNoteKind as Kind;
use super::table::{Kind as RowKind, TABLE};
use super::value::MAX_VALUE_BYTES;
use super::*;

fn read(text: &[u8]) -> (OptionSet, Vec<OptionNote>) {
    read_options(text).unwrap()
}

fn kinds(text: &[u8]) -> Vec<Kind> {
    read(text).1.into_iter().map(|note| note.kind).collect()
}

/// Text of the value of a key after a read of `text`.
fn value(text: &[u8], key: &str) -> String {
    read(text).0.get(key).unwrap().to_string()
}

fn read_as(key: &'static str, written: &str, used: &str) -> Kind {
    Kind::ValueReadAs {
        key,
        written: written.into(),
        used: used.into(),
    }
}

fn not_used(key: &'static str, value: &str) -> Kind {
    Kind::ValueNotUsed {
        key,
        value: value.into(),
    }
}

/// The key lines of a stored option file: the key and the text between `(` and the
/// last `)` of the comment.
fn key_lines(file: &str) -> Vec<(&str, Option<&str>)> {
    file.lines()
        .filter(|line| !line.starts_with('#') && line.contains('='))
        .map(|line| {
            let name = line.split('=').next().unwrap().trim_end();
            let comment = line
                .split_once(" # (")
                .map(|(_, rest)| rest.strip_suffix(')').unwrap());
            (name, comment)
        })
        .collect()
}

#[test]
fn table_holds_the_keys_of_the_kinds() {
    let count = |wanted: fn(&RowKind) -> bool| TABLE.iter().filter(|row| wanted(&row.kind)).count();
    assert_eq!(count(|kind| matches!(kind, RowKind::Choice(_))), 36);
    assert_eq!(count(|kind| matches!(kind, RowKind::Number(_))), 56);
    assert_eq!(count(|kind| matches!(kind, RowKind::Integer(_))), 13);
    assert_eq!(count(|kind| matches!(kind, RowKind::Text)), 23);
    for (index, row) in TABLE.iter().enumerate() {
        let first = TABLE.iter().position(|other| other.name.contains(row.name));
        assert_eq!(first, Some(index), "{}: found first", row.name);
        if let Some(OptionValue::Choice { name, .. }) = OptionSet::default().get(row.name) {
            assert!(!name.is_empty(), "{}: default word", row.name);
        }
    }
}

/// The written file holds the comment text of every key.
#[test]
fn table_order_and_comment_texts_are_those_of_the_stored_files() {
    let written = include_str!("../../../../testdata/options/lists_written.conf");
    let expected: Vec<_> = TABLE
        .iter()
        .map(|row| {
            let comment = (!row.comment.is_empty()).then_some(row.comment);
            (row.name, comment)
        })
        .collect();
    assert_eq!(key_lines(written), expected);
    // Older versions of RTKLIB wrote other words for these two keys.
    let older = ["pos1-tidecorr", "pos2-rejionno"];
    for file in [
        include_str!("../../../../testdata/options/f9p_ppk.conf"),
        include_str!("../../../../testdata/options/rtknavi_example.conf"),
    ] {
        let lines = key_lines(file);
        assert_eq!(lines.len(), 125);
        let mut rows = TABLE.iter();
        for (name, comment) in lines {
            let row = rows.find(|row| row.name == name).expect(name);
            if let Some(comment) = comment.filter(|_| !older.contains(&name)) {
                assert_eq!(comment, row.comment, "{name}");
            }
        }
    }
}

/// The defaults of an option file, typed by hand.
const DEFAULTS: &str = "\
pos1-posmode=kinematic pos1-frequency=l1+l2 pos1-soltype=forward pos1-elmask=15
pos1-snrmask_r=off pos1-snrmask_b=off pos1-snrmask_L1=0,0,0,0,0,0,0,0,0
pos1-snrmask_L2=0,0,0,0,0,0,0,0,0 pos1-snrmask_L5=0,0,0,0,0,0,0,0,0
pos1-snrmask_L6=0,0,0,0,0,0,0,0,0 pos1-dynamics=on pos1-tidecorr=0 pos1-ionoopt=brdc
pos1-tropopt=saas pos1-sateph=brdc pos1-posopt1=off pos1-posopt2=off pos1-posopt3=off
pos1-posopt4=off pos1-posopt5=off pos1-posopt6=off pos1-exclsats= pos1-navsys=45
pos2-armode=fix-and-hold pos2-gloarmode=fix-and-hold pos2-bdsarmode=off
pos2-arfilter=on pos2-arthres=3 pos2-arthresmin=3 pos2-arthresmax=3 pos2-arthres1=0.25
pos2-arthres2=0 pos2-arthres3=1e-09 pos2-arthres4=1e-05 pos2-varholdamb=0.1
pos2-gainholdamb=0.01 pos2-arlockcnt=0 pos2-minfixsats=4 pos2-minholdsats=5
pos2-mindropsats=10 pos2-arelmask=0 pos2-arminfix=20 pos2-armaxiter=1
pos2-elmaskhold=0 pos2-aroutcnt=20 pos2-maxage=30 pos2-syncsol=off
pos2-slipthres=0.05 pos2-dopthres=0 pos2-rejionno=5 pos2-rejphase=5 pos2-rejcode=30
pos2-niter=1 pos2-baselen=0 pos2-basesig=0 out-solformat=llh out-outhead=on
out-outopt=off out-outvel=off out-timesys=gpst out-timeform=hms out-timendec=3
out-degform=deg out-fieldsep= out-outsingle=off out-maxsolstd=0 out-height=ellipsoidal
out-geoid=internal out-solstatic=all out-nmeaintv1=0 out-nmeaintv2=0 out-outstat=off
stats-eratio1=300 stats-eratio2=300 stats-eratio5=300 stats-eratio6=300
stats-errphase=0.003 stats-errphaseel=0.003 stats-errphasebl=0 stats-errdoppler=1
stats-snrmax=52 stats-errsnr=0 stats-errrcv=0 stats-stdbias=30 stats-stdiono=0.03
stats-stdtrop=0.3 stats-prnaccelh=0.1 stats-prnaccelv=0.01 stats-prnbias=0.0001
stats-prniono=0.001 stats-prntrop=0.0001 stats-prnpos=0 stats-clkstab=5e-12
ant1-postype=llh ant1-pos1=0 ant1-pos2=0 ant1-pos3=0 ant1-anttype= ant1-antdele=0
ant1-antdeln=0 ant1-antdelu=0 ant2-postype=llh ant2-pos1=0 ant2-pos2=0 ant2-pos3=0
ant2-anttype= ant2-antdele=0 ant2-antdeln=0 ant2-antdelu=0 ant2-maxaveep=1
ant2-initrst=on misc-timeinterp=off misc-sbasatsel=0 misc-rnxopt1= misc-rnxopt2=
misc-pppopt= file-satantfile= file-rcvantfile= file-staposfile= file-geoidfile=
file-ionofile= file-dcbfile= file-eopfile= file-blqfile= file-tempdir=
file-geexefile= file-solstatfile= file-tracefile=";

#[test]
fn defaults_are_those_of_an_option_file() {
    let set = OptionSet::default();
    let typed: Vec<String> = DEFAULTS.split_whitespace().map(str::to_owned).collect();
    let stored: Vec<String> = set
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    assert_eq!(stored, typed);
    assert_eq!(read(b""), (set, Vec::new()));
}

#[test]
fn comments_blank_lines_and_line_ends_are_no_content() {
    let file =
        b"# head\n\n \t \npos1-elmask =1 # =9\r\npos2-arthres =2 \t\x07\nout-fieldsep = ; # x\n";
    assert_eq!(kinds(file), []);
    assert_eq!(value(file, "pos1-elmask"), "1");
    assert_eq!(value(file, "pos2-arthres"), "2");
    assert_eq!(value(file, "out-fieldsep"), " ;");
    // A NUL byte ends the line.
    assert_eq!(value(b"pos1-elmask =2\x005\n", "pos1-elmask"), "2");
    // The last line needs no line end.
    assert_eq!(value(b"pos1-elmask =7", "pos1-elmask"), "7");
}

#[test]
fn a_file_with_cr_line_ends_is_one_line() {
    // Only a LF ends a line, as in RTKLIB-EX.
    let file = b"pos1-elmask =1\rpos2-arthres =2\r";
    let whole = read_as("pos1-elmask", "1\rpos2-arthres =2", "1");
    assert_eq!(kinds(file), [whole]);
    assert_eq!(value(file, "pos1-elmask"), "1");
    let default = OptionSet::default();
    let kept = default.get("pos2-arthres").unwrap().to_string();
    assert_eq!(value(file, "pos2-arthres"), kept);
    // A comment at the start hides the whole file.
    assert_eq!(read(b"# head\rpos1-elmask =1\r"), (default, Vec::new()));
}

#[test]
fn a_line_without_equal_sign_or_key_is_not_used() {
    assert_eq!(kinds(b"pos1-elmask 9\n"), [Kind::NoEqualSign]);
    let notes = read(b"# x\n\nfoo\n").1;
    assert_eq!(notes[0].line, 3);
}

#[test]
fn the_value_is_all_after_the_first_equal_sign() {
    assert_eq!(value(b"file-dcbfile = a=b\n", "file-dcbfile"), " a=b");
}

#[test]
fn the_order_of_lines_has_no_other_meaning() {
    let first = read(b"ant1-pos1 =1\nant1-postype =xyz\npos1-elmask =2\n");
    let other = read(b"pos1-elmask =2\nant1-postype =xyz\nant1-pos1 =1\n");
    assert_eq!(first, other);
}

/// KD-OF3: RTKLIB-EX sets the first key.
#[test]
fn kd_of3_an_empty_key_is_ignored() {
    assert_eq!(kinds(b"=2\n \t=2\n")[0], Kind::EmptyKey);
    assert_eq!(value(b"=0\n", "pos1-posmode"), "kinematic");
}

#[test]
fn a_part_of_a_key_is_the_first_key_that_holds_it() {
    let part = |name: &str, key| Kind::PartOfKey {
        name: name.into(),
        key,
    };
    assert_eq!(kinds(b"snrmask =1\n"), [part("snrmask", "pos1-snrmask_r")]);
    assert_eq!(value(b"snrmask =1\n", "pos1-snrmask_r"), "on");
    assert_eq!(
        kinds(b"frequency=l1\n"),
        [part("frequency", "pos1-frequency")]
    );
    // Upper case and a blank before the key are no key.
    for name in ["POS1-ELMASK", " pos1-elmask"] {
        let line = format!("{name} =1\n");
        assert_eq!(
            kinds(line.as_bytes()),
            [Kind::UnknownKey { name: name.into() }]
        );
    }
}

#[test]
fn a_byte_order_mark_hides_the_first_key() {
    let file = "\u{feff}pos1-elmask =1\n";
    let name = "\u{feff}pos1-elmask".to_owned();
    assert_eq!(kinds(file.as_bytes()), [Kind::UnknownKey { name }]);
    assert_eq!(value(file.as_bytes(), "pos1-elmask"), "15");
}

#[test]
fn the_last_good_value_of_a_repeated_key_counts() {
    let again = Kind::Repeated {
        key: "pos1-dynamics",
    };
    assert_eq!(
        kinds(b"pos1-dynamics =off\npos1-dynamics =on\n"),
        std::slice::from_ref(&again)
    );
    assert_eq!(
        kinds(b"pos1-dynamics =off\npos1-dynamics =x\n"),
        [again, not_used("pos1-dynamics", "x")]
    );
    assert_eq!(
        value(b"pos1-dynamics =off\npos1-dynamics =x\n", "pos1-dynamics"),
        "off"
    );
}

/// Two names of one value: a note only when the second name changes the value.
#[test]
fn the_two_names_of_the_reject_limit_share_one_value() {
    let same = b"pos2-rejionno =4\npos2-rejphase =4\n";
    assert_eq!(kinds(same), []);
    let other = b"pos2-rejionno =4\npos2-rejphase =6\n";
    assert_eq!(
        kinds(other),
        [Kind::Repeated {
            key: "pos2-rejphase"
        }]
    );
    let (set, _) = read(other);
    assert_eq!(set.get("pos2-rejionno"), Some(&OptionValue::Number(6.0)));
    assert_eq!(set.get("pos2-rejphase"), set.get("pos2-rejionno"));
    let both: Vec<_> = set
        .iter()
        .filter(|(key, _)| key.starts_with("pos2-rej") && *key != "pos2-rejcode")
        .map(|(_, value)| value.to_string())
        .collect();
    assert_eq!(both, ["6", "6"]);
}

/// The line `misc-pppopt =` with a value of `length` bytes and a comment that fills the
/// line up to `total` bytes.
fn text_line(byte: u8, length: usize, total: usize) -> Vec<u8> {
    let mut line = b"misc-pppopt =".to_vec();
    line.resize(line.len() + length, byte);
    if total > line.len() {
        line.push(b'#');
        line.resize(total, b'c');
    }
    line.push(b'\n');
    line
}

/// KD-OF4: RTKLIB-EX reads a long line as two lines.
#[test]
fn kd_of4_a_long_line_is_read_whole_or_skipped() {
    let long = text_line(b'a', 2087, 0);
    assert_eq!(kinds(&long), []);
    assert_eq!(value(&long, "misc-pppopt").len(), 2087);
    let longest = text_line(b'a', MAX_VALUE_BYTES, MAX_LINE_BYTES);
    assert_eq!(kinds(&longest), []);
    assert_eq!(value(&longest, "misc-pppopt").len(), MAX_VALUE_BYTES);
    // At the limit with no line end.
    let mut last = longest.clone();
    last.pop();
    assert_eq!(kinds(&last), []);
    for total in [MAX_LINE_BYTES + 1, 3 * MAX_LINE_BYTES] {
        let mut file = text_line(b'a', MAX_VALUE_BYTES, total);
        file.extend_from_slice(b"pos1-elmask =3\nfoo\n");
        let notes = read(&file).1;
        let lines: Vec<_> = notes.iter().map(|note| (note.line, &note.kind)).collect();
        assert_eq!(lines, [(1, &Kind::LineTooLong), (3, &Kind::NoEqualSign)]);
        assert_eq!(value(&file, "pos1-elmask"), "3");
        assert_eq!(value(&file, "misc-pppopt"), "");
    }
}

/// The limit of a value counts the bytes as UTF-8, where a byte that is not UTF-8
/// takes three.
#[test]
fn a_value_has_a_limit_as_utf_8() {
    let key = "misc-pppopt";
    let taken = text_line(b'a', MAX_VALUE_BYTES, 0);
    assert_eq!(kinds(&taken), []);
    let mut set = read(&taken).0;
    let text = set.get(key).unwrap().to_string();
    assert_eq!(text.len(), MAX_VALUE_BYTES);
    set.set(key, &text).unwrap();
    assert!(set.set(key, &format!("{text}a")).is_err());

    let replaced = text_line(0xff, 21_838, 0);
    assert_eq!(kinds(&replaced), [Kind::NotUtf8 { key }]);
    assert_eq!(value(&replaced, key).len(), 3 * 21_838);

    for file in [
        text_line(b'a', MAX_VALUE_BYTES + 1, 0),
        text_line(0xff, 21_839, 0),
    ] {
        let found = kinds(&file);
        assert!(matches!(&found[0], Kind::ValueNotUsed { key: at, .. } if *at == key));
        assert_eq!(value(&file, key), "");
    }
}

#[test]
fn a_word_is_its_text_its_beginning_or_its_number() {
    for text in ["dual-freq", "3"] {
        let file = format!("pos1-ionoopt ={text}\n");
        assert_eq!(kinds(file.as_bytes()), []);
        assert_eq!(value(file.as_bytes(), "pos1-ionoopt"), "dual-freq");
    }
    assert_eq!(
        kinds(b"pos1-ionoopt =dual\n"),
        [read_as("pos1-ionoopt", "dual", "dual-freq")]
    );
    // The first word of the list, also for an empty text.
    assert_eq!(
        kinds(b"pos1-ionoopt =\n"),
        [read_as("pos1-ionoopt", "", "off")]
    );
    assert_eq!(
        kinds(b"pos1-ionoopt =est\n"),
        [read_as("pos1-ionoopt", "est", "est-stec")]
    );
    for text in ["03", "9", " 2", "hold", "Off", "+1", "-0"] {
        let file = format!("pos2-armode ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [not_used("pos2-armode", text)]);
        assert_eq!(value(file.as_bytes(), "pos2-armode"), "fix-and-hold");
    }
}

#[test]
fn a_whole_number_is_read_as_far_as_it_goes() {
    let key = "pos1-navsys";
    for (text, used) in [("5.9", "5"), ("gps+glo", "0"), ("", "0"), ("7x", "7")] {
        let file = format!("{key} ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [read_as(key, text, used)]);
    }
    for text in ["-1", "+12", " 4", "2147483647", "-2147483648"] {
        let file = format!("{key} ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [], "{text}");
    }
    assert_eq!(kinds(b"pos1-tidecorr =off\n"), []);
    assert_eq!(value(b"pos1-tidecorr =off\n", "pos1-tidecorr"), "0");
    let other = [read_as("pos1-tidecorr", "on", "0")];
    assert_eq!(kinds(b"pos1-tidecorr =on\n"), other);
}

#[test]
fn a_number_is_read_as_far_as_it_goes() {
    let key = "pos1-elmask";
    for (text, used) in [
        ("17,5", "17"),
        ("2d1", "2"),
        ("none", "0"),
        ("", "0"),
        (".", "0"),
    ] {
        let file = format!("{key} ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [read_as(key, text, used)]);
    }
    for (text, used) in [("0x", "0"), ("1e+", "1")] {
        let file = format!("{key} ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [read_as(key, text, used)]);
    }
    for (text, used) in [
        (" 1.25e1", "12.5"),
        (".0030", "0.003"),
        ("250.", "250"),
        ("\t\x0b+2E-7", "2e-07"),
        ("1e-999", "0"),
    ] {
        let file = format!("{key} ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [], "{text}");
        assert_eq!(value(file.as_bytes(), key), used, "{text}");
    }
}

/// KD-OF7: RTKLIB-EX takes each of these.
#[test]
fn kd_of7_a_value_that_is_no_finite_number_or_word_is_not_used() {
    for text in ["0x14", "-0X.8", "nan", "-inf", "Infinity", "1e999"] {
        let file = format!("pos1-elmask ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [not_used("pos1-elmask", text)]);
        assert_eq!(value(file.as_bytes(), "pos1-elmask"), "15");
    }
    for text in ["99999999999", "-2147483649"] {
        let file = format!("pos1-navsys ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [not_used("pos1-navsys", text)]);
        assert_eq!(value(file.as_bytes(), "pos1-navsys"), "45");
    }
    for text in ["off,1:on", "1:on", "on,2"] {
        let file = format!("pos1-posopt3 ={text}\n");
        assert_eq!(kinds(file.as_bytes()), [not_used("pos1-posopt3", text)]);
    }
    let mask = b"pos1-snrmask_L1 =1,nan,3\n";
    assert_eq!(kinds(mask), [not_used("pos1-snrmask_L1", "1,nan,3")]);
    assert_eq!(value(mask, "pos1-snrmask_L1"), "0,0,0,0,0,0,0,0,0");
    // Only the first nine fields are levels.
    let ninth = b"pos1-snrmask_L1 =1,2,3,4,5,6,7,8,nan\n";
    let refused = [not_used("pos1-snrmask_L1", "1,2,3,4,5,6,7,8,nan")];
    assert_eq!(kinds(ninth), refused);
    let tenth = b"pos1-snrmask_L1 =1,2,3,4,5,6,7,8,9,nan\n";
    let used = "1,2,3,4,5,6,7,8,9";
    let guessed = read_as("pos1-snrmask_L1", "1,2,3,4,5,6,7,8,9,nan", used);
    assert_eq!(kinds(tenth), [guessed]);
    assert_eq!(value(tenth, "pos1-snrmask_L1"), used);
}

/// KD-OF1: RTKLIB-EX writes over other data.
#[test]
fn kd_of1_a_long_text_is_taken_whole() {
    for (key, length) in [("out-fieldsep", 100), ("ant1-anttype", 3000)] {
        let text = "x".repeat(length);
        let file = format!("{key} ={text}\n");
        assert_eq!(kinds(file.as_bytes()), []);
        assert_eq!(value(file.as_bytes(), key), text);
    }
}

/// KD-OF2: RTKLIB-EX keeps the mask levels of the file before.
#[test]
fn kd_of2_each_read_starts_from_the_defaults() {
    let masked = read(b"pos1-snrmask_L1 =40,40,40,40,40,40,40,40,40\n").0;
    assert_ne!(masked, OptionSet::default());
    assert_eq!(read(b"pos1-elmask =15\n").0, OptionSet::default());
}

/// KD-OF6: RTKLIB-EX cuts the byte.
#[test]
fn kd_of6_a_byte_above_127_at_the_end_stays() {
    let file = "file-dcbfile =caf\u{e9}\n".as_bytes();
    assert_eq!(kinds(file), []);
    assert_eq!(value(file, "file-dcbfile"), "caf\u{e9}");
    let latin = b"file-dcbfile =caf\xe9\n";
    let key = "file-dcbfile";
    assert_eq!(kinds(latin), [Kind::NotUtf8 { key }]);
    assert_eq!(value(latin, key), "caf\u{fffd}");
}

#[test]
fn a_mask_is_nine_levels() {
    let key = "pos1-snrmask_L1";
    for (text, used, note) in [
        ("1,2,3,4,5,6,7,8,9", "1,2,3,4,5,6,7,8,9", false),
        ("", "0,0,0,0,0,0,0,0,0", false),
        (" 1.5,2,3,4,5,6,7,8, 9", "1.5,2,3,4,5,6,7,8,9", false),
        // An empty field falls out and the later levels move down.
        ("1,,3,4,5,6,7,8,9", "1,3,4,5,6,7,8,9,0", true),
        ("1,2,3", "1,2,3,0,0,0,0,0,0", true),
        ("1,2,3,4,5,6,7,8,9,10", "1,2,3,4,5,6,7,8,9", true),
        ("1,x,3dB,4,5,6,7,8,9", "1,0,3,4,5,6,7,8,9", true),
    ] {
        let file = format!("{key} ={text}\n");
        assert_eq!(value(file.as_bytes(), key), used, "{text}");
        let notes = if note {
            vec![read_as(key, text, used)]
        } else {
            Vec::new()
        };
        assert_eq!(kinds(file.as_bytes()), notes, "{text}");
    }
}

#[test]
fn a_satellite_list_is_read_word_by_word() {
    let key = "pos1-exclsats";
    for (text, used, note) in [
        ("R14 G05 +E14", "G05 R14 +E14", false),
        ("5 120 193 S21", "G05 J01 120 121", false),
        ("", "", false),
        ("G07,G08", "G07", true),
        ("G07\tG08", "G07", true),
        ("G07x", "G07", true),
        ("G7 G07", "G07", true),
        ("+G07 G07", "G07", true),
        ("G07 +G07", "+G07", true),
        ("g05 G99 -G08 L01 G-1 -5 G G0x 40 ++5", "+G05", true),
        ("G+7 +C01 I02", "G07 +C01 I02", false),
    ] {
        let file = format!("{key} ={text}\n");
        assert_eq!(value(file.as_bytes(), key), used, "{text}");
        let notes = if note {
            vec![read_as(key, text, used)]
        } else {
            Vec::new()
        };
        assert_eq!(kinds(file.as_bytes()), notes, "{text}");
    }
}

#[test]
fn no_note_holds_the_value_of_an_unknown_key_or_a_line_without_equal_sign() {
    let notes = read(b"user-password =secret\nsecret\n=secret\n").1;
    assert_eq!(notes.len(), 3);
    for note in notes {
        assert!(!format!("{note} {note:?}").contains("secret"));
    }
}

#[test]
fn a_note_is_a_line_of_text() {
    let file = b"pos1-dynamics = off\nfoo =1\nelmask =1x\npos1-elmask =2\x1b\x1b9\n";
    let texts: Vec<String> = read(file).1.iter().map(ToString::to_string).collect();
    assert_eq!(
        texts,
        [
            "line 1: pos1-dynamics: value \" off\" is not used",
            "line 2: unknown key \"foo\"",
            "line 3: \"elmask\" is read as key pos1-elmask",
            "line 3: pos1-elmask: value \"1x\" is read as \"1\"",
            "line 4: pos1-elmask: key is given again",
            "line 4: pos1-elmask: value \"2\\u{1b}\\u{1b}9\" is read as \"2\"",
        ]
    );
}

#[test]
fn read_of_a_missing_file_is_an_error() {
    let missing = read_options_file("no/such/file.conf");
    assert!(matches!(missing, Err(Error::Io(_))));
}

#[test]
fn get_takes_a_whole_key_only() {
    let set = OptionSet::default();
    assert_eq!(set.get("pos1-elmask"), Some(&OptionValue::Number(15.0)));
    assert_eq!(set.get("elmask"), None);
    assert_eq!(set.get(""), None);
}

#[test]
fn set_takes_an_exact_value() {
    let mut set = OptionSet::default();
    for (key, text, stored) in [
        ("pos1-elmask", "1e1", "10"),
        ("pos1-navsys", "-1", "-1"),
        ("pos1-posmode", "3", "static"),
        ("pos2-rejphase", "7", "7"),
        ("pos1-exclsats", "R01 +5", "+G05 R01"),
        ("pos1-snrmask_L1", "", "0,0,0,0,0,0,0,0,0"),
        ("out-fieldsep", " ", ""),
        ("out-fieldsep", "\\t", "\\t"),
        ("file-dcbfile", " a b", " a b"),
        ("file-dcbfile", "a\rb", "a\rb"),
        ("file-dcbfile", "a\x1bb", "a\x1bb"),
        ("file-dcbfile", "a\tb", "a\tb"),
        ("file-dcbfile", "a\u{85}", "a\u{85}"),
    ] {
        set.set(key, text).unwrap();
        assert_eq!(set.get(key).unwrap().to_string(), stored, "{key} {text}");
    }
    assert_eq!(set.get("pos2-rejionno"), Some(&OptionValue::Number(7.0)));
}

#[test]
fn set_refuses_a_value_that_is_not_exact_and_changes_nothing() {
    let mut set = OptionSet::default();
    let long = "x".repeat(MAX_LINE_BYTES);
    for (key, text) in [
        ("elmask", "1"),
        ("pos1-elmask", "1deg"),
        ("pos1-elmask", " 1"),
        ("pos1-elmask", ""),
        ("pos1-elmask", "nan"),
        ("pos1-elmask", "1e999"),
        ("pos1-navsys", "1.5"),
        ("pos1-navsys", "99999999999"),
        ("pos1-tidecorr", "off"),
        ("pos1-posmode", "stat"),
        ("pos1-posmode", ""),
        ("pos1-exclsats", "G07,G08"),
        ("pos1-exclsats", "G07 G07"),
        ("pos1-snrmask_L1", "35,35"),
        ("file-dcbfile", "a#b"),
        ("file-dcbfile", "a\nb"),
        ("file-dcbfile", "a\0b"),
        ("file-dcbfile", "a\x07"),
        ("file-dcbfile", "a\x7f"),
        ("file-dcbfile", "a\r"),
        ("pos1-elmask", "\r1"),
        ("file-dcbfile", "a "),
        ("file-dcbfile", "a\t"),
        ("file-dcbfile", &long),
    ] {
        let error = set.set(key, text).unwrap_err();
        assert!(matches!(&error, Error::OptionFile { key: given, .. } if given == key));
        assert_eq!(set, OptionSet::default(), "{key}");
    }
    let error = set.set("pos1-elmask", "secret").unwrap_err();
    assert_eq!(error.to_string(), "option pos1-elmask: value is not exact");
}

#[test]
fn a_number_has_the_fewest_digits() {
    for (number, text) in [
        (0.0, "0"),
        (-0.0, "-0"),
        (38.5, "38.5"),
        (0.0001, "0.0001"),
        (0.000_01, "1e-05"),
        (5e-12, "5e-12"),
        (100_000_000_000_000.0, "100000000000000"),
        (1e15, "1e+15"),
        (-1.5e100, "-1.5e+100"),
        (0.1 + 0.2, "0.30000000000000004"),
    ] {
        assert_eq!(OptionValue::Number(number).to_string(), text);
    }
}

fn written(set: &OptionSet, comment: &str) -> Vec<u8> {
    let mut file = Vec::new();
    set.write(&mut file, comment).unwrap();
    file
}

/// Writes a set and reads the file: the same set and no note.
fn assert_reads_back(set: &OptionSet, comment: &str) {
    let (read, notes) = read(&written(set, comment));
    assert_eq!(notes, []);
    assert_eq!(&read, set);
}

/// The line of a key in the written file of a set.
fn line_of(set: &OptionSet, key: &str) -> String {
    let file = String::from_utf8(written(set, "c")).unwrap();
    let start = format!("{key} ");
    let line = file.lines().find(|line| line.starts_with(&start));
    line.unwrap().to_owned()
}

#[test]
fn kd_of5_a_mask_level_keeps_its_digits() {
    let mut set = OptionSet::default();
    set.set("pos1-snrmask_L1", "38.5,40.25,41,0,43,0,0,0,0")
        .unwrap();
    assert_eq!(
        line_of(&set, "pos1-snrmask_L1"),
        "pos1-snrmask_L1    =38.5,40.25,41,0,43,0,0,0,0"
    );
    assert_reads_back(&set, "c");
}

#[test]
fn kd_of8_a_number_keeps_all_digits() {
    let mut set = OptionSet::default();
    // 17 digits; 15 digits give 0.3, another number.
    set.set("pos1-elmask", "0.30000000000000004").unwrap();
    assert_eq!(
        line_of(&set, "pos1-elmask"),
        "pos1-elmask        =0.30000000000000004 # (deg)"
    );
    assert_reads_back(&set, "c");
}

#[test]
fn a_long_text_and_control_characters_are_written_and_read() {
    let mut set = OptionSet::default();
    let long = "a".repeat(MAX_VALUE_BYTES);
    set.set("misc-pppopt", &long).unwrap();
    set.set("misc-rnxopt1", " a\rb\x1bc=d").unwrap();
    set.set("file-tracefile", "\u{e9} x").unwrap();
    assert_reads_back(&set, "c");
}

#[test]
fn the_comment_is_one_line_that_fits() {
    let set = OptionSet::default();
    let head = |comment: &str| {
        let file = written(&set, comment);
        let end = file.windows(2).position(|pair| pair == b"\n\n").unwrap();
        file[..end].to_vec()
    };
    assert_eq!(head("a\r\nb"), b"# a  b");
    assert_eq!(head(""), b"#");
    // Two bytes for each character: the cut falls between characters.
    let long = "\u{e9}".repeat(MAX_LINE_BYTES);
    assert_eq!(head(&long).len(), MAX_LINE_BYTES);
    assert_eq!(head(&format!("x{long}")).len(), MAX_LINE_BYTES - 1);
    assert_reads_back(&set, &long);
    assert_reads_back(&set, "a\npos1-elmask =1");
}

/// A sink that fails at the write or only at the flush.
struct Failing {
    write: bool,
}

impl std::io::Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.write {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn an_error_of_the_sink_is_returned() {
    for write in [true, false] {
        let result = OptionSet::default().write(Failing { write }, "");
        assert!(matches!(result, Err(crate::Error::Io(_))), "write: {write}");
    }
}
