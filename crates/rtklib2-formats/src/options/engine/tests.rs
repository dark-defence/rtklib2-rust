use super::super::table::TABLE;
use super::*;
use crate::pos::{PosAngleForm, PosForm, PosHeight, PosOptions, PosTimeForm, PosTimeSystem};
use rtklib2_core::ephemeris::EphemerisSource;
use rtklib2_core::post::{Direction, PostMethod};
use rtklib2_core::spp::SppIonosphere;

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

/// The values of a set with an empty list of each kind: no integer search.
const CLEAN: [(&str, &str); 1] = [("pos2-armode", "off")];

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
        &["movingbase", "ppp-kine", "ppp-static", "ppp-fixed"],
        relative("pos1-posmode"),
    );
    check_values(
        "pos1-posmode",
        &["dgps", "static", "static-start"],
        ["", "", "", ""],
    );
    // With the default `llh` and no position the value is in no list; the engine
    // refuses it.
    check_values("pos1-posmode", &["fixed"], ["", "", "", ""]);
    check_values("pos1-posmode", &["single"], ["pos1-posmode", "", "", ""]);
    check_values("pos1-soltype", &["backward"], ["pos1-soltype", "", "", ""]);
    check_values(
        "pos1-soltype",
        &["combined", "combined-nophasereset"],
        ["pos1-soltype", "", "", ""],
    );
    check_values("pos1-sateph", &["brdc+sbas"], both("pos1-sateph"));
    // The engines take precise products and corrections; a run of a whole file does not.
    check_values(
        "pos1-sateph",
        &["precise", "brdc+ssrapc", "brdc+ssrcom"],
        ["", "", "", "pos1-sateph"],
    );
    check_values("pos1-tidecorr", &["1", "4", "7"], ["", "", "", ""]);
    check_values(
        "pos1-ionoopt",
        &["off", "sbas", "dual-freq", "est-stec", "ionex-tec"],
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
    for key in ["ant1-anttype", "ant2-anttype"] {
        check_values(key, &["1"], relative(key));
    }
    for key in [
        "ant1-antdele",
        "ant1-antdeln",
        "ant1-antdelu",
        "ant2-antdele",
        "ant2-antdeln",
        "ant2-antdelu",
    ] {
        check_values(key, &["1"], ["", "", "", ""]);
    }
    check_values("pos1-posopt2", &["on"], ["", "", "", ""]);
    check_values(
        "ant2-postype",
        &["single", "posfile", "rinexhead"],
        ["ant2-postype", "", "", ""],
    );
    check_values("ant2-postype", &["rtcm"], relative("ant2-postype"));
    check_values("ant2-postype", &["xyz"], ["", "", "", ""]);
    for key in ["misc-rnxopt1", "misc-rnxopt2", "file-dcbfile"] {
        check_values(key, &["x"], both(key));
    }
    for key in [
        "pos2-arminfix",
        "pos2-aroutcnt",
        "pos2-mindropsats",
        "pos2-minfixsats",
        "pos2-minholdsats",
        "pos2-niter",
    ] {
        check_values(key, &["-1"], relative(key));
        check_values(key, &["0"], ["", "", "", ""]);
    }
}

#[test]
fn values_that_depend_on_another_key_are_listed() {
    let single = ("pos1-posmode", "single");
    check(&[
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

/// Each word of `pos1-soltype` gives the direction of a run over whole files.
#[test]
fn each_word_of_the_solution_type_gives_its_direction() {
    for (word, direction) in [
        ("forward", Direction::Forward),
        ("backward", Direction::Backward),
        ("combined", Direction::Combined),
        ("combined-nophasereset", Direction::CombinedKeepFilter),
    ] {
        let set = set_of(&[("pos1-soltype", word)]);
        assert_eq!(set.post_options().0.direction, direction, "{word}");
    }
}

/// The Doppler error has a field in the options of both engines, so no value of it is
/// in a list, also not in a run that writes its single point solutions.
#[test]
fn a_doppler_error_goes_into_the_options_of_both_engines() {
    for (value, field) in [("10", 10.0), ("0", 0.0), ("-1", -1.0), ("0.001", 0.001)] {
        let doppler = ("stats-errdoppler", value);
        for values in [&[doppler][..], &[doppler, ("out-outsingle", "on")]] {
            check(&[(values, ["", "", "", ""])]);
            let set = set_of(values);
            assert_eq!(set.spp_options().0.doppler_error, field, "{values:?}");
            assert_eq!(set.rtk_options().0.doppler_error, field, "{values:?}");
        }
    }
}

/// `qzs-brdc` has a field in the options of the single point solution. A word that is in
/// its list leaves the field at the default; a relative run lists none of them.
#[test]
fn the_ionosphere_of_qzss_goes_into_the_single_point_options() {
    let single = ("pos1-posmode", "single");
    let qzss = ("pos1-ionoopt", "qzs-brdc");
    check(&[
        (&[qzss], ["", "", "", ""]),
        (&[qzss, single], ["pos1-posmode", "", "", ""]),
    ]);
    let field = |value| {
        set_of(&[("pos1-ionoopt", value)])
            .spp_options()
            .0
            .ionosphere
    };
    assert_eq!(field("qzs-brdc"), SppIonosphere::BroadcastQzss);
    for value in ["brdc", "off", "sbas", "dual-freq", "est-stec", "ionex-tec"] {
        assert_eq!(field(value), SppIonosphere::Broadcast, "{value}");
    }
}

#[test]
fn keys_of_the_solution_file_are_listed_for_a_whole_run_only() {
    let (key, value) = ("out-geoid", "egm96");
    let nmea = ("out-solformat", "nmea");
    check(&[(&[(key, value), nmea], ["", "", "", key])]);
    let single = ("pos1-posmode", "single");
    check(&[(&[(key, value), nmea, single], ["pos1-posmode", "", "", key])]);
    assert_eq!(keys(&set_of(&[(key, value), nmea]).pos_options().1), [key]);
    // No list names the status file: a program reads the key itself.
    check_values("out-outstat", &["state", "residual"], ["", "", "", ""]);
}

/// A value of a key of the solution file that the writer can do is not listed.
#[test]
fn values_of_the_writer_are_not_listed() {
    for (key, value) in [
        ("out-solformat", "xyz"),
        ("out-solformat", "enu"),
        ("out-solformat", "nmea"),
        ("out-nmeaintv1", "-1"),
        ("out-nmeaintv1", "600"),
        ("out-nmeaintv2", "-1"),
        ("out-outhead", "off"),
        ("out-timesys", "utc"),
        ("out-timesys", "jst"),
        ("out-timeform", "tow"),
        ("out-timendec", "-1"),
        ("out-degform", "dms"),
        ("out-outopt", "on"),
        ("out-fieldsep", ";"),
        ("out-outvel", "on"),
        ("out-height", "geodetic"),
        ("out-height", "ellipsoidal"),
        ("out-maxsolstd", "-1"),
        ("out-maxsolstd", "1"),
    ] {
        check_values(key, &[value], ["", "", "", ""]);
        assert_eq!(set_of(&[(key, value)]).pos_options().1, [], "{key}={value}");
    }
}

/// A geoid model that is not built in is listed where the solution file has geoid
/// heights: latitude and longitude with geodetic heights, or NMEA sentences. With
/// ellipsoidal heights, XYZ or east, north, up the model has no effect, and the built-in
/// one is never listed, also not with a model file.
#[test]
fn a_geoid_model_that_is_not_built_in_is_listed_for_geoid_heights() {
    let geodetic = ("out-height", "geodetic");
    for model in ["egm96", "egm08_2.5", "egm08_1", "gsi2000"] {
        let geoid = ("out-geoid", model);
        check(&[
            (&[geoid, geodetic], ["", "", "", "out-geoid"]),
            (
                &[geoid, ("out-solformat", "nmea")],
                ["", "", "", "out-geoid"],
            ),
            (&[geoid], ["", "", "", ""]),
            (
                &[geoid, geodetic, ("out-solformat", "xyz")],
                ["", "", "", ""],
            ),
            (
                &[geoid, geodetic, ("out-solformat", "enu")],
                ["", "", "", ""],
            ),
        ]);
        assert_eq!(
            keys(&set_of(&[geoid, geodetic]).pos_options().1),
            ["out-geoid"]
        );
    }
    let file = ("file-geoidfile", "model.bin");
    check(&[(
        &[("out-geoid", "internal"), geodetic, file],
        ["", "", "", ""],
    )]);
}

/// The defaults of a file are the defaults of the writer but for the time form `hms`.
#[test]
fn writer_options_of_the_default_set() {
    let set = OptionSet::default();
    let expected = PosOptions {
        time_form: PosTimeForm::Calendar,
        ..PosOptions::default()
    };
    assert_eq!(set.pos_options(), (expected, Vec::new()));
    assert!(set.writes_header());
    assert!(!set_of(&[("out-outhead", "off")]).writes_header());
}

/// Each word of the writer keys gives its field. A negative number of decimals is 0, an
/// empty separator stays empty, and a key that is listed leaves the default.
#[test]
fn each_writer_field_takes_the_value_of_its_key() {
    let options = |values: &[(&str, &str)]| set_of(values).pos_options().0;
    for (word, form) in [
        ("llh", PosForm::Geodetic),
        ("xyz", PosForm::Ecef),
        ("enu", PosForm::Baseline),
        ("nmea", PosForm::Nmea),
    ] {
        assert_eq!(options(&[("out-solformat", word)]).form, form, "{word}");
    }
    let read = options(&[("out-nmeaintv1", "600"), ("out-nmeaintv2", "-1")]);
    assert_eq!(
        (read.nmea_interval, read.nmea_satellite_interval),
        (600.0, -1.0)
    );
    for (word, angle_form) in [
        ("deg", PosAngleForm::Degrees),
        ("dms", PosAngleForm::DegreesMinutesSeconds),
    ] {
        assert_eq!(options(&[("out-degform", word)]).angle_form, angle_form);
    }
    for (word, system) in [
        ("gpst", PosTimeSystem::Gps),
        ("utc", PosTimeSystem::Utc),
        ("jst", PosTimeSystem::Jst),
    ] {
        assert_eq!(options(&[("out-timesys", word)]).time_system, system);
    }
    for (word, height) in [
        ("ellipsoidal", PosHeight::Ellipsoidal),
        ("geodetic", PosHeight::Geodetic),
    ] {
        assert_eq!(options(&[("out-height", word)]).height, height, "{word}");
    }
    for form in ["llh", "xyz", "enu"] {
        let read = options(&[("out-outvel", "on"), ("out-solformat", form)]);
        assert!(read.velocity, "{form}");
    }
    assert!(!options(&[("out-outvel", "off")]).velocity);
    for (value, limit) in [("-1", None), ("0", None), ("0.34", Some(0.34))] {
        let read = options(&[("out-maxsolstd", value)]);
        assert_eq!(read.max_deviation, limit, "{value}");
    }
    let week = options(&[("out-timeform", "tow")]);
    assert_eq!(week.time_form, PosTimeForm::Week);
    for (value, decimals) in [("-1", 0), ("0", 0), ("12", 12), ("25", 25)] {
        let read = options(&[("out-timendec", value)]);
        assert_eq!(read.time_decimals, decimals, "{value}");
    }
    for (value, separator) in [(" ", ""), (";", ";"), ("\\t", "\\t")] {
        let read = options(&[("out-fieldsep", value)]);
        assert_eq!((read.separator.as_str(), read.base), (separator, None));
        assert_eq!(read.option_lines, Vec::<String>::new());
    }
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
    assert_eq!(values, 22);
}

/// The defaults of the file ask for `fix-and-hold` for both keys, and the engine has
/// both. `autocal` and `fix-and-hold` fill their field, also without GLONASS in the
/// systems.
#[test]
fn defaults_of_the_file_ask_for_an_integer_search() {
    use AmbiguityMode::{Continuous, FixAndHold, Instantaneous, Off};
    type SearchCase<'a> = (
        &'a [(&'a str, &'a str)],
        &'a str,
        AmbiguityMode,
        GlonassAmbiguity,
    );
    let on = GlonassAmbiguity::On;
    let held = GlonassAmbiguity::FixAndHold;
    let auto = GlonassAmbiguity::AutoCalibration;
    let cases: [SearchCase; 8] = [
        (&[], "", FixAndHold, held),
        (&[("pos1-navsys", "1")], "", FixAndHold, held),
        (&[("pos2-armode", "off")], "", Off, held),
        (&[("pos2-armode", "continuous")], "", Continuous, held),
        (&[("pos2-gloarmode", "on")], "", FixAndHold, on),
        (
            &[("pos2-armode", "off"), ("pos2-gloarmode", "autocal")],
            "",
            Off,
            auto,
        ),
        (
            &[
                ("pos2-armode", "instantaneous"),
                ("pos2-gloarmode", "autocal"),
                ("pos1-navsys", "1"),
            ],
            "",
            Instantaneous,
            auto,
        ),
        (
            &[("pos2-gloarmode", "off")],
            "",
            FixAndHold,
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

/// The defaults of the integer search stand in two places, the table of the keys and the
/// options of the engine: they are equal.
#[test]
fn the_keys_and_the_engine_have_the_same_defaults_of_the_search() {
    let (options, _) = OptionSet::default().rtk_options();
    assert_eq!(options.ambiguity, RtkOptions::default().ambiguity);
}

/// Each key with a field has a value of its own here, so a field that takes the value of
/// another key differs.
#[test]
fn each_field_takes_the_value_of_its_key() {
    let set = set_of(&[
        ("pos1-posmode", "static"),
        ("pos1-frequency", "l1+l2+l5+l6"),
        ("pos1-elmask", "11"),
        ("pos1-snrmask_r", "on"),
        ("pos1-snrmask_L1", "1,2,3,4,5,6,7,8,9"),
        ("pos1-snrmask_L2", "11,12,13,14,15,16,17,18,19"),
        ("pos1-snrmask_L5", "21,22,23,24,25,26,27,28,29"),
        ("pos1-snrmask_L6", "31,32,33,34,35,36,37,38,39"),
        ("pos1-dynamics", "off"),
        ("pos1-ionoopt", "dual-freq"),
        ("pos1-tropopt", "est-ztdgrad"),
        ("pos1-posopt5", "on"),
        ("pos1-exclsats", "G05 +E14"),
        ("pos1-navsys", "127"),
        ("pos2-armode", "continuous"),
        ("pos2-gloarmode", "off"),
        ("pos2-bdsarmode", "on"),
        ("pos2-arfilter", "off"),
        ("pos2-arthres", "4"),
        ("pos2-arthresmin", "5"),
        ("pos2-arthresmax", "6"),
        ("pos2-arthres1", "0.5"),
        ("pos2-arlockcnt", "7"),
        ("pos2-minfixsats", "8"),
        ("pos2-mindropsats", "9"),
        ("pos2-arelmask", "12"),
        ("pos2-arminfix", "13"),
        ("pos2-varholdamb", "0.25"),
        ("pos2-gainholdamb", "0.125"),
        ("pos2-minholdsats", "6"),
        ("pos2-elmaskhold", "21"),
        ("pos2-arthres2", "-0.25"),
        ("pos2-arthres3", "0.0625"),
        ("pos2-arthres4", "0.5"),
        ("pos2-aroutcnt", "14"),
        ("pos2-maxage", "15"),
        ("pos2-slipthres", "0.25"),
        ("pos2-dopthres", "16"),
        ("pos2-rejphase", "17"),
        ("pos2-rejcode", "18"),
        ("pos2-niter", "3"),
        ("pos2-baselen", "19"),
        ("pos2-basesig", "20"),
        ("out-outsingle", "on"),
        ("misc-timeinterp", "on"),
        ("stats-eratio1", "101"),
        ("stats-eratio2", "102"),
        ("stats-eratio5", "103"),
        ("stats-eratio6", "104"),
        ("stats-errphase", "0.004"),
        ("stats-errphaseel", "0.005"),
        ("stats-errphasebl", "0.006"),
        ("stats-snrmax", "50"),
        ("stats-errsnr", "0.007"),
        ("stats-errrcv", "0.008"),
        ("stats-stdbias", "31"),
        ("stats-stdiono", "0.04"),
        ("stats-stdtrop", "0.4"),
        ("stats-prnaccelh", "0.2"),
        ("stats-prnaccelv", "0.02"),
        ("stats-prnbias", "0.0002"),
        ("stats-prniono", "0.002"),
        ("stats-prntrop", "0.0003"),
        ("stats-clkstab", "1e-11"),
    ]);
    let systems = [
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::Qzss,
        System::BeiDou,
        System::Navic,
        System::Sbas,
    ];
    let mask = SnrMask::try_new(
        [1, 11, 21, 31].map(|first| std::array::from_fn(|level| f64::from(first + level as i32))),
    )
    .unwrap();
    let excluded = vec!["G05".parse::<Satellite>().unwrap()];
    let included = vec!["E14".parse::<Satellite>().unwrap()];

    let mut spp = SppOptions::default();
    spp.elevation_mask = 11.0_f64.to_radians();
    spp.systems = systems.to_vec();
    spp.raim = true;
    spp.phase_error = 0.004;
    spp.phase_error_elevation = 0.005;
    spp.error_ratio = 101.0;
    spp.snr_max = 50.0;
    spp.snr_error = 0.007;
    spp.receiver_error = 0.008;
    spp.snr_mask = Some(mask.clone());
    spp.excluded_satellites = excluded.clone();
    spp.included_satellites = included.clone();
    assert_eq!(set.spp_options().0, spp);

    let mut rtk = RtkOptions::default();
    rtk.mode = RtkMode::Static;
    rtk.frequencies = 4;
    rtk.systems = systems.to_vec();
    rtk.elevation_mask = 11.0_f64.to_radians();
    rtk.dynamics = false;
    rtk.ionosphere = RtkIonosphere::IonoFree;
    rtk.troposphere = RtkTroposphere::EstimateGradient;
    rtk.raim = true;
    rtk.max_outage = 14;
    rtk.min_lock = 7;
    rtk.max_age = 15.0;
    rtk.slip_threshold_gf = Some(0.25);
    rtk.slip_threshold_doppler = Some(16.0);
    rtk.max_innovation_phase = 17.0;
    rtk.max_innovation_code = 18.0;
    rtk.iterations = 3;
    rtk.output_single = true;
    rtk.interpolate_base = true;
    rtk.baseline = Some(BaselineConstraint::new(19.0, 20.0));
    rtk.error_ratio = [101.0, 102.0, 103.0, 104.0];
    rtk.phase_error = 0.004;
    rtk.phase_error_elevation = 0.005;
    rtk.phase_error_baseline = 0.006;
    rtk.snr_max = 50.0;
    rtk.snr_error = 0.007;
    rtk.snr_mask = mask;
    rtk.snr_mask_rover = true;
    rtk.snr_mask_base = false;
    rtk.excluded_satellites = excluded;
    rtk.included_satellites = included;
    rtk.receiver_error = 0.008;
    rtk.clock_stability = 1e-11;
    rtk.bias_std = 31.0;
    rtk.ionosphere_std = 0.04;
    rtk.troposphere_std = 0.4;
    rtk.bias_noise = 0.0002;
    rtk.ionosphere_noise = 0.002;
    rtk.troposphere_noise = 0.0003;
    rtk.acceleration_noise_horizontal = 0.2;
    rtk.acceleration_noise_vertical = 0.02;
    rtk.position_variance_limit = 0.5;
    rtk.ambiguity.mode = AmbiguityMode::Continuous;
    rtk.ambiguity.glonass = GlonassAmbiguity::Off;
    rtk.ambiguity.beidou = true;
    rtk.ambiguity.filter_new_satellites = false;
    rtk.ambiguity.ratio_threshold = 4.0;
    rtk.ambiguity.ratio_threshold_min = 5.0;
    rtk.ambiguity.ratio_threshold_max = 6.0;
    rtk.ambiguity.elevation_mask = 12.0_f64.to_radians();
    rtk.ambiguity.min_fixed_satellites = 8;
    rtk.ambiguity.min_drop_pairs = 9;
    rtk.ambiguity.min_fixed_epochs = 13;
    rtk.ambiguity.hold_variance = 0.25;
    rtk.ambiguity.hold_gain = 0.125;
    rtk.ambiguity.min_hold_pairs = 6;
    rtk.ambiguity.hold_elevation_mask = 21.0_f64.to_radians();
    rtk.ambiguity.glonass_bias = -0.25;
    rtk.ambiguity.glonass_bias_variance = 0.0625;
    rtk.ambiguity.glonass_bias_noise = 0.5;
    assert_eq!(set.rtk_options().0, rtk);

    let base = set_of(&[("pos1-snrmask_b", "on")]).rtk_options().0;
    assert_eq!((base.snr_mask_rover, base.snr_mask_base), (false, true));
}

#[test]
fn values_without_a_field_keep_the_default_of_the_engine() {
    let set = set_of(&[
        ("pos1-posmode", "dgps"),
        ("pos2-aroutcnt", "-1"),
        ("pos2-niter", "-1"),
        ("pos2-minfixsats", "-1"),
        ("pos2-mindropsats", "-1"),
        ("pos2-arminfix", "-1"),
        ("pos2-minholdsats", "-1"),
    ]);
    let (options, _) = set.rtk_options();
    let default = RtkOptions::default();
    assert_eq!(options.mode, RtkMode::Dgps);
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

/// `ant1-postype` is read in the mode `fixed` only. There the engine alone takes `llh`
/// and `xyz`, a run over whole files each word but `rtcm`.
#[test]
fn the_rover_position_type_is_listed_in_the_fixed_mode_only() {
    let fixed = ("pos1-posmode", "fixed");
    let key = "ant1-postype";
    for word in ["single", "posfile", "rinexhead"] {
        check(&[(&[fixed, (key, word)], [key, "", "", ""])]);
    }
    check(&[(&[fixed, (key, "rtcm")], [key, "", key, key])]);
    check(&[(&[fixed, (key, "xyz")], ["", "", "", ""])]);
    for mode in ["kinematic", "dgps", "static", "static-start"] {
        for word in ["single", "posfile", "rinexhead", "rtcm"] {
            check(&[(&[("pos1-posmode", mode), (key, word)], ["", "", "", ""])]);
        }
    }
}

/// The rover position goes into the engine options in the mode `fixed`, and into no
/// other mode. The back way writes it as `xyz` and each bit comes back.
#[test]
fn the_rover_position_goes_into_the_options_of_the_fixed_mode_and_back() {
    let numbers = [-3_976_219.663_4, 3_382_372.540_1, 3_652_513.050_4];
    for mode in ["kinematic", "dgps", "static"] {
        let set = set_of(&[
            ("pos1-posmode", mode),
            ("ant1-postype", "xyz"),
            ("ant1-pos1", "1"),
        ]);
        assert_eq!(set.rtk_options().0.rover_position, None, "{mode}");
    }
    let mut set = set_of(&[("pos2-armode", "off"), ("ant1-postype", "llh")]);
    let mut options = RtkOptions::default();
    options.ambiguity.mode = AmbiguityMode::Off;
    options.mode = RtkMode::Fixed;
    options.rover_position = Some(EcefPosition::from_raw(numbers));
    set.set_rtk_options(&options);
    let (read, unsupported) = set.rtk_options();
    assert_eq!(unsupported, []);
    let bits = |position: Option<EcefPosition>| {
        position.map(|position| position.into_array().map(f64::to_bits))
    };
    assert_eq!(bits(read.rover_position), bits(options.rover_position));
    assert_eq!(read, options);
    assert_eq!(
        set.get("ant1-postype").map(ToString::to_string),
        Some("xyz".into())
    );
    options.rover_position = None;
    set.set_rtk_options(&options);
    assert_eq!(set.rtk_options().0, options);
    options.mode = RtkMode::Dgps;
    set.set_rtk_options(&options);
    assert_eq!(set.rtk_options().0.mode, RtkMode::Dgps);
}

/// Without an antenna file the options take the deltas and the variation switch; the
/// types are listed.
#[test]
fn deltas_and_the_variation_switch_go_into_the_options() {
    let set = set_of(&[
        ("pos1-posopt2", "on"),
        ("ant1-anttype", "A"),
        ("ant1-antdele", "1"),
        ("ant1-antdeln", "2"),
        ("ant1-antdelu", "3"),
        ("ant2-antdele", "4"),
        ("ant2-antdeln", "5"),
        ("ant2-antdelu", "6"),
    ]);
    let (options, unsupported) = set.rtk_options();
    assert!(options.antenna_variation);
    assert_eq!(options.antenna_rover.delta.into_array(), [1.0, 2.0, 3.0]);
    assert_eq!(options.antenna_base.delta.into_array(), [4.0, 5.0, 6.0]);
    assert!(options.antenna_rover.phase_centers.is_empty());
    let keys: Vec<_> = unsupported.iter().map(|value| value.key).collect();
    assert_eq!(keys, ["ant1-anttype"]);
}

/// `out-solstatic` asks a run over whole files for one solution; the run itself takes no
/// note of it outside the static modes.
#[test]
fn the_solution_of_a_static_run_gives_its_option() {
    for (word, one) in [("all", false), ("single", true)] {
        let set = set_of(&[("out-solstatic", word)]);
        let (options, unsupported) = set.post_options();
        assert_eq!(options.one_solution, one, "{word}");
        assert_eq!(unsupported, [], "{word}");
    }
}

// Source: the option `pos1-sateph` of RTKLIB-EX and the variants of the field.
#[test]
fn ephemeris_sources_have_a_field_and_a_way_back() {
    for (word, source) in [
        ("brdc", EphemerisSource::Broadcast),
        ("precise", EphemerisSource::Precise),
        ("brdc+ssrapc", EphemerisSource::CorrectedAntenna),
        ("brdc+ssrcom", EphemerisSource::CorrectedMass),
        ("brdc+sbas", EphemerisSource::Broadcast),
    ] {
        let set = set_of(&[("pos1-sateph", word)]);
        assert_eq!(set.spp_options().0.ephemeris, source, "{word}");
        assert_eq!(set.rtk_options().0.ephemeris, source, "{word}");
        let run = set.post_options().0.method;
        let PostMethod::Relative(rtk) = run else {
            panic!("{word}: a relative run");
        };
        assert_eq!(rtk.ephemeris, source, "{word}");
    }
    for source in [
        EphemerisSource::Precise,
        EphemerisSource::CorrectedAntenna,
        EphemerisSource::CorrectedMass,
        EphemerisSource::Broadcast,
    ] {
        let mut set = set_of(&[("pos1-sateph", "brdc+sbas")]);
        let mut options = RtkOptions::default();
        options.ephemeris = source;
        set.set_rtk_options(&options);
        assert_eq!(set.rtk_options().0.ephemeris, source);
        let mut set = set_of(&[("pos1-sateph", "brdc+ssrcom")]);
        let mut options = SppOptions::default();
        options.ephemeris = source;
        set.set_spp_options(&options);
        assert_eq!(set.spp_options().0.ephemeris, source);
    }
}
