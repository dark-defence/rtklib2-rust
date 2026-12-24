use super::super::table::TABLE;
use super::*;

/// A set with these values over the defaults.
fn set_of(values: &[(&str, &str)]) -> OptionSet {
    let mut set = OptionSet::default();
    for (key, value) in values {
        set.set(key, value).unwrap();
    }
    set
}

fn keys(list: &[UnsupportedOption]) -> Vec<&str> {
    list.iter().map(|option| option.key).collect()
}

/// The values of a set with an empty list of each kind: no integer search, and the time
/// form of the solution file that the library writes.
const CLEAN: [(&str, &str); 2] = [("pos2-armode", "off"), ("out-timeform", "tow")];

/// The values over [`CLEAN`], and the keys that are in the lists of `rtk_options`,
/// `spp_options`, `post_options` and `unsupported`, each as words.
type Case<'a> = (&'a [(&'a str, &'a str)], [&'a str; 4]);

fn check(cases: &[Case]) {
    for (values, expected) in cases {
        let set = set_of(&[&CLEAN[..], values].concat());
        let lists = [
            set.rtk_options().1,
            set.spp_options().1,
            set.post_options().1,
            set.unsupported(),
        ];
        for (list, expected) in lists.iter().zip(expected) {
            let expected: Vec<&str> = expected.split_whitespace().collect();
            assert_eq!(keys(list), expected, "{values:?}");
        }
    }
}

/// A case for each value: the same keys in each list.
fn check_values(key: &str, values: &[&str], expected: [&str; 4]) {
    for value in values {
        check(&[(&[(key, *value)], expected)]);
    }
}

#[test]
fn each_key_of_the_table_has_a_state() {
    let states: Vec<&str> = STATES.iter().map(|(key, _)| *key).collect();
    let table: Vec<&str> = TABLE.iter().map(|row| row.name).collect();
    assert_eq!(states, table);
    for (key, state) in &STATES {
        if let NoEffect(reason) = state {
            assert!(!reason.is_empty(), "{key}");
        }
    }
    check(&[(&[], ["", "", "", ""])]);
}

/// Keys of the engines: the lists of a relative run and of a single point run.
#[test]
fn values_of_the_engines_are_listed() {
    let relative = |key| [key, "", key, key];
    let both = |key| [key, key, key, key];
    check_values(
        "pos1-posmode",
        &[
            "dgps",
            "movingbase",
            "fixed",
            "ppp-kine",
            "ppp-static",
            "ppp-fixed",
        ],
        relative("pos1-posmode"),
    );
    check_values(
        "pos1-posmode",
        &["static", "static-start"],
        ["", "", "", ""],
    );
    check_values("pos1-posmode", &["single"], ["pos1-posmode", "", "", ""]);
    check_values("pos1-soltype", &["backward"], ["pos1-soltype", "", "", ""]);
    check_values(
        "pos1-soltype",
        &["combined", "combined-nophasereset"],
        relative("pos1-soltype"),
    );
    check_values(
        "pos1-sateph",
        &["precise", "brdc+sbas", "brdc+ssrapc", "brdc+ssrcom"],
        both("pos1-sateph"),
    );
    check_values("pos1-tidecorr", &["1", "4"], relative("pos1-tidecorr"));
    check_values(
        "pos1-ionoopt",
        &[
            "off",
            "sbas",
            "dual-freq",
            "est-stec",
            "ionex-tec",
            "qzs-brdc",
        ],
        ["", "pos1-ionoopt", "", ""],
    );
    check_values(
        "pos1-tropopt",
        &["off", "sbas"],
        ["", "pos1-tropopt", "", ""],
    );
    check_values(
        "pos1-tropopt",
        &["est-ztd", "est-ztdgrad"],
        ["", "", "", ""],
    );
    for key in [
        "ant1-anttype",
        "ant1-antdele",
        "ant1-antdeln",
        "ant1-antdelu",
        "ant2-anttype",
        "ant2-antdele",
        "ant2-antdeln",
        "ant2-antdelu",
    ] {
        check_values(key, &["1"], relative(key));
    }
    check_values(
        "ant2-postype",
        &["single", "posfile", "rinexhead", "rtcm"],
        relative("ant2-postype"),
    );
    check_values("ant2-postype", &["xyz"], ["", "", "", ""]);
    for key in ["misc-rnxopt1", "misc-rnxopt2", "file-dcbfile"] {
        check_values(key, &["x"], both(key));
    }
    for key in [
        "pos2-arminfix",
        "pos2-aroutcnt",
        "pos2-mindropsats",
        "pos2-minfixsats",
        "pos2-niter",
    ] {
        check_values(key, &["-1"], relative(key));
        check_values(key, &["0"], ["", "", "", ""]);
    }
}

#[test]
fn values_that_depend_on_another_key_are_listed() {
    let single = ("pos1-posmode", "single");
    let doppler = ("stats-errdoppler", "2");
    let one = ("out-solstatic", "single");
    let listed = "out-solstatic";
    check(&[
        (&[doppler], ["", "stats-errdoppler", "", ""]),
        (&[doppler, ("out-outsingle", "on")], ["stats-errdoppler"; 4]),
        (
            &[doppler, single],
            [
                "pos1-posmode",
                "stats-errdoppler",
                "stats-errdoppler",
                "stats-errdoppler",
            ],
        ),
        (&[one], ["", "", "", ""]),
        (&[one, ("pos1-posmode", "static")], ["", "", listed, listed]),
        (
            &[one, ("pos1-posmode", "static-start")],
            ["", "", listed, listed],
        ),
        (&[one, single], ["pos1-posmode", "", "", ""]),
        (
            &[("pos1-soltype", "combined"), single],
            ["pos1-posmode pos1-soltype", "", "", ""],
        ),
        (
            &[("pos1-ionoopt", "off"), single],
            [
                "pos1-posmode",
                "pos1-ionoopt",
                "pos1-ionoopt",
                "pos1-ionoopt",
            ],
        ),
    ]);
    for (key, value) in [
        ("ant2-pos1", "91"),
        ("ant2-pos2", "181"),
        ("ant1-pos1", "-91"),
        ("ant1-pos2", "-181"),
    ] {
        check_values(key, &[value], [key, "", key, key]);
        let antenna = &key[..4];
        let form = format!("{antenna}-postype");
        check(&[(&[(key, value), (&form, "xyz")], ["", "", "", ""])]);
    }
}

#[test]
fn keys_of_the_solution_file_are_listed_for_a_whole_run_only() {
    for (key, value) in [
        ("out-solformat", "xyz"),
        ("out-solformat", "enu"),
        ("out-solformat", "nmea"),
        ("out-outhead", "off"),
        ("out-outopt", "on"),
        ("out-outvel", "on"),
        ("out-timesys", "utc"),
        ("out-timesys", "jst"),
        ("out-timeform", "hms"),
        ("out-timendec", "2"),
        ("out-degform", "dms"),
        ("out-fieldsep", ";"),
        ("out-maxsolstd", "1"),
        ("out-height", "geodetic"),
        ("out-outstat", "state"),
        ("out-outstat", "residual"),
    ] {
        check(&[(&[(key, value)], ["", "", "", key])]);
        let single = ("pos1-posmode", "single");
        check(&[(&[(key, value), single], ["pos1-posmode", "", "", key])]);
    }
    check_values("out-maxsolstd", &["-1"], ["", "", "", ""]);
}

#[test]
fn values_with_no_effect_are_not_listed() {
    let mut values = 0;
    for (key, state) in &STATES {
        if let NoEffect(_) = state {
            let value = match OptionSet::default().get(key) {
                Some(OptionValue::Choice { number: 0, .. }) => "1",
                Some(OptionValue::Choice { .. }) => "0",
                _ => "7",
            };
            check_values(key, &[value], ["", "", "", ""]);
            values += 1;
        }
    }
    assert_eq!(values, 33);
}
