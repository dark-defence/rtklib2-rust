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

/// The defaults of the file ask for `fix-and-hold`; the fields then hold the defaults
/// of the engine.
#[test]
fn defaults_of_the_file_ask_for_an_integer_search() {
    use AmbiguityMode::{Continuous, Instantaneous, Off};
    let cases: [(&[(&str, &str)], &str, AmbiguityMode, GlonassAmbiguity); 8] = [
        (&[], "pos2-armode pos2-gloarmode", Off, GlonassAmbiguity::On),
        (
            &[("pos1-navsys", "1")],
            "pos2-armode",
            Off,
            GlonassAmbiguity::On,
        ),
        (&[("pos2-armode", "off")], "", Off, GlonassAmbiguity::On),
        (
            &[("pos2-armode", "continuous")],
            "pos2-gloarmode",
            Continuous,
            GlonassAmbiguity::On,
        ),
        (
            &[("pos2-armode", "instantaneous")],
            "pos2-gloarmode",
            Instantaneous,
            GlonassAmbiguity::On,
        ),
        (
            &[("pos2-armode", "off"), ("pos2-gloarmode", "autocal")],
            "pos2-gloarmode",
            Off,
            GlonassAmbiguity::On,
        ),
        (
            &[
                ("pos2-armode", "off"),
                ("pos2-gloarmode", "autocal"),
                ("pos1-navsys", "1"),
            ],
            "",
            Off,
            GlonassAmbiguity::On,
        ),
        (
            &[("pos2-gloarmode", "off")],
            "pos2-armode",
            Off,
            GlonassAmbiguity::Off,
        ),
    ];
    for (values, expected, mode, glonass) in cases {
        let set = set_of(values);
        let (options, list) = set.rtk_options();
        let expected: Vec<&str> = expected.split_whitespace().collect();
        assert_eq!(keys(&list), expected, "{values:?}");
        assert_eq!(keys(&set.post_options().1), expected, "{values:?}");
        assert_eq!(
            (options.ambiguity.mode, options.ambiguity.glonass),
            (mode, glonass)
        );
    }
}

/// Each key with a field has a value of its own here, so a field that takes the value of
/// another key differs.
#[test]
fn values_without_a_field_keep_the_default_of_the_engine() {
    let set = set_of(&[
        ("pos1-posmode", "dgps"),
        ("pos2-aroutcnt", "-1"),
        ("pos2-niter", "-1"),
        ("pos2-minfixsats", "-1"),
        ("pos2-mindropsats", "-1"),
        ("pos2-arminfix", "-1"),
    ]);
    let (options, _) = set.rtk_options();
    let default = RtkOptions::default();
    assert_eq!(options.mode, RtkMode::Kinematic);
    assert_eq!(options.max_outage, default.max_outage);
    assert_eq!(options.iterations, default.iterations);
    assert_eq!(options.ambiguity, default.ambiguity);
    let off = set_of(&[("pos2-dopthres", "-1"), ("pos2-baselen", "-1")])
        .rtk_options()
        .0;
    assert_eq!((off.slip_threshold_doppler, off.baseline), (None, None));
    let none = set_of(&[("pos2-slipthres", "0"), ("pos2-niter", "0")])
        .rtk_options()
        .0;
    assert_eq!((none.slip_threshold_gf, none.iterations), (Some(0.0), 0));
}

#[test]
fn positions_come_from_their_form() {
    for (antenna, position) in [
        ("ant1", OptionSet::rover_position as fn(&OptionSet) -> _),
        ("ant2", OptionSet::base_position),
    ] {
        let of = |form: &str, numbers: [&str; 3]| {
            let keys = [1, 2, 3].map(|n| format!("{antenna}-pos{n}"));
            let form_key = format!("{antenna}-postype");
            let mut values = vec![(form_key.as_str(), form)];
            values.extend(keys.iter().map(String::as_str).zip(numbers));
            position(&set_of(&values))
        };
        let xyz = EcefPosition::from_raw([1.5, -2.0, 3.0]);
        assert_eq!(of("xyz", ["1.5", "-2", "3"]), Some(xyz));
        // On the equator at 90 degrees east the point is on the y axis, at the WGS84
        // radius of the equator plus the height.
        let [x, y, z] = of("llh", ["0", "90", "10"]).unwrap().into_array();
        assert!(x.abs() < 1e-6 && (y - 6_378_147.0).abs() < 1e-6 && z == 0.0);
        assert_eq!(of("xyz", ["0", "0", "0"]), None);
        assert_eq!(of("llh", ["0", "0", "0"]), None);
        assert_eq!(of("llh", ["91", "0", "0"]), None);
        assert_eq!(of("llh", ["0", "181", "0"]), None);
        for form in ["single", "posfile", "rinexhead", "rtcm"] {
            assert_eq!(of(form, ["1", "2", "3"]), None, "{form}");
        }
    }
}

#[test]
fn a_value_that_cannot_be_printed_is_escaped() {
    for (value, printed) in [
        ("a\u{1b}[31mb", "a\\u{1b}[31mb"),
        ("a\tb", "a\\tb"),
        ("a\u{85}", "a\\u{85}"),
        ("C:\\ant\\igs14.atx", "C:\\ant\\igs14.atx"),
        ("'a' \"b\"", "'a' \"b\""),
    ] {
        let list = set_of(&[("misc-rnxopt1", value), ("pos2-armode", "off")])
            .rtk_options()
            .1;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].value, value);
        assert_eq!(list[0].to_string(), format!("misc-rnxopt1={printed}"));
    }
}
