//! The way back from engine options. Expected values are typed from the rules of the
//! documentation of `set_rtk_options` and from the words and units of an option file.

use super::degrees;
use crate::options::OptionSet;
use rtklib2_core::coord::{EcefPosition, EnuVector};
use rtklib2_core::rtk::{AmbiguityMode, BaselineConstraint, RtkOptions};
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{SppIonosphere, SppOptions};

fn text(set: &OptionSet, key: &str) -> String {
    set.get(key).unwrap().to_string()
}

fn set_of(values: &[(&str, &str)]) -> OptionSet {
    let mut set = OptionSet::default();
    for (key, value) in values {
        set.set(key, value).unwrap();
    }
    set
}

fn changed_keys(set: &OptionSet) -> Vec<&'static str> {
    let default = OptionSet::default();
    set.iter()
        .zip(default.iter())
        .filter(|(value, other)| value.1 != other.1)
        .map(|((key, _), _)| key)
        .collect()
}

#[test]
fn default_options_change_no_key_of_the_relative_run() {
    let mut set = OptionSet::default();
    set.set_rtk_options(&RtkOptions::default());
    assert!(changed_keys(&set).is_empty());
    let words = (text(&set, "pos2-armode"), text(&set, "pos2-gloarmode"));
    assert_eq!(words, ("fix-and-hold".into(), "fix-and-hold".into()));
    let mut set = OptionSet::default();
    set.set_spp_options(&SppOptions::default());
    assert_eq!(changed_keys(&set), ["pos1-posmode"]);
}

/// Keys with no field that decide what an engine can do, each with a value that no
/// engine does.
const WITHOUT_FIELD: [(&str, &str); 6] = [
    ("pos1-soltype", "combined"),
    ("ant1-anttype", "A"),
    ("ant2-anttype", "A"),
    ("misc-rnxopt1", "-X"),
    ("misc-rnxopt2", "-X"),
    ("file-dcbfile", "a.dcb"),
];

/// Keys that the way back leaves: of the solution file, of the positions and of precise
/// point positioning.
const KEPT: [(&str, &str); 8] = [
    ("out-solformat", "xyz"),
    ("out-solstatic", "single"),
    ("out-timeform", "tow"),
    ("ant1-pos1", "1.5"),
    ("ant2-postype", "single"),
    ("ant2-pos3", "7"),
    ("misc-pppopt", "-X"),
    ("file-satantfile", "a.atx"),
];

#[test]
fn keys_without_a_field_get_the_value_of_the_engine() {
    let default = OptionSet::default();
    for single in [false, true] {
        let mut set = set_of(&[&WITHOUT_FIELD[..], &KEPT].concat());
        if single {
            set.set_spp_options(&SppOptions::default());
        } else {
            set.set_rtk_options(&RtkOptions::default());
        }
        for (key, _) in WITHOUT_FIELD {
            assert_eq!(set.get(key), default.get(key), "{key}");
        }
        for (key, value) in KEPT {
            assert_eq!(text(&set, key), value, "{key}");
        }
    }
}

#[test]
fn engine_names_become_words_of_the_file() {
    let mut set = set_of(&[("pos1-ionoopt", "sbas"), ("pos1-tropopt", "off")]);
    set.set_rtk_options(&RtkOptions::default());
    assert_eq!(text(&set, "pos1-ionoopt"), "brdc");
    assert_eq!(text(&set, "pos1-tropopt"), "saas");
    let mut set = set_of(&[("pos1-ionoopt", "est-stec"), ("pos1-tropopt", "est-ztd")]);
    set.set_spp_options(&SppOptions::default());
    assert_eq!(text(&set, "pos1-ionoopt"), "brdc");
    assert_eq!(text(&set, "pos1-tropopt"), "saas");
}

#[test]
fn a_satellite_in_both_lists_is_written_as_excluded() {
    let ids =
        |ids: &[&str]| -> Vec<Satellite> { ids.iter().map(|id| id.parse().unwrap()).collect() };
    let mut options = SppOptions::default();
    options.excluded_satellites = ids(&["R14", "G07", "G07"]);
    options.included_satellites = ids(&["E14", "G07"]);
    let mut set = OptionSet::default();
    set.set_spp_options(&options);
    assert_eq!(text(&set, "pos1-exclsats"), "G07 R14 +E14");
}

#[test]
fn values_that_a_file_cannot_hold_leave_their_keys() {
    let mut options = RtkOptions::default();
    options.max_age = f64::NAN;
    options.elevation_mask = f64::INFINITY;
    options.frequencies = 5;
    options.max_outage = u32::MAX;
    options.baseline = Some(BaselineConstraint::new(f64::MAX, f64::NEG_INFINITY));
    options.doppler_error = f64::NAN;
    let mut set = set_of(&[
        ("pos2-maxage", "7"),
        ("pos1-elmask", "8"),
        ("pos1-frequency", "l1"),
        ("pos2-aroutcnt", "9"),
        ("pos2-basesig", "3"),
        ("stats-errdoppler", "3"),
    ]);
    set.set_rtk_options(&options);
    let kept = [
        ("pos2-maxage", "7"),
        ("pos1-elmask", "8"),
        ("pos1-frequency", "l1"),
        ("pos2-aroutcnt", "9"),
        ("pos2-basesig", "3"),
        ("stats-errdoppler", "3"),
    ];
    for (key, value) in kept {
        assert_eq!(text(&set, key), value, "{key}");
    }
}

#[test]
fn a_doppler_error_comes_back_from_both_engines() {
    for value in [10.0, 0.0, -1.0] {
        let mut spp = SppOptions::default();
        spp.doppler_error = value;
        let mut set = OptionSet::default();
        set.set_spp_options(&spp);
        assert_eq!(set.spp_options().0.doppler_error, value);
        let mut rtk = RtkOptions::default();
        rtk.doppler_error = value;
        set = OptionSet::default();
        set.set_rtk_options(&rtk);
        assert_eq!(set.rtk_options().0.doppler_error, value);
    }
}

#[test]
fn the_ionosphere_of_the_single_point_options_comes_back() {
    for (ionosphere, word) in [
        (SppIonosphere::Broadcast, "brdc"),
        (SppIonosphere::BroadcastQzss, "qzs-brdc"),
    ] {
        let mut options = SppOptions::default();
        options.ionosphere = ionosphere;
        let mut set = OptionSet::default();
        set.set_spp_options(&options);
        assert_eq!(text(&set, "pos1-ionoopt"), word);
        assert_eq!(set.spp_options(), (options, Vec::new()));
    }
}

#[test]
fn values_that_do_the_same_are_read_as_one() {
    let mut options = RtkOptions::default();
    options.slip_threshold_gf = None;
    options.slip_threshold_doppler = Some(0.0);
    options.baseline = Some(BaselineConstraint::new(0.0, 0.5));
    options.ambiguity.mode = AmbiguityMode::Instantaneous;
    let mut set = OptionSet::default();
    set.set_rtk_options(&options);
    let read = set.rtk_options().0;
    assert_eq!(read.slip_threshold_gf, Some(0.0));
    assert_eq!(read.slip_threshold_doppler, None);
    assert_eq!(read.baseline, None);
    assert_eq!(read.ambiguity.mode, AmbiguityMode::Instantaneous);
}

#[test]
fn angles_are_written_with_the_fewest_digits() {
    for angle in [0.0, 15.0, 17.5, 0.1, -3.3, 41.2500001, 1e-7] {
        let written = degrees(f64::to_radians(angle));
        assert_eq!(written.to_string(), angle.to_string());
    }
}

#[test]
fn base_position_is_written_as_xyz() {
    let position =
        EcefPosition::try_new(-3_978_242.437_1, 3_382_841.171_5, 3_649_902.766_7).unwrap();
    let mut set = set_of(&[("ant2-postype", "rinexhead")]);
    set.set_base_position(&position);
    assert_eq!(text(&set, "ant2-postype"), "xyz");
    assert_eq!(text(&set, "ant2-pos1"), "-3978242.4371");
    assert_eq!(set.base_position(), Some(position));
}

/// The deltas and the variation switch come back; a type key stays empty, because a
/// file cannot hold phase centers.
#[test]
fn the_antennas_come_back_as_deltas_and_a_switch() {
    let mut options = RtkOptions::default();
    options.antenna_variation = true;
    options.antenna_rover.delta = EnuVector::from_raw([0.01, -0.02, 1.5]);
    options.antenna_base.delta = EnuVector::from_raw([0.03, 0.04, 0.1]);
    let mut set = set_of(&[("ant1-anttype", "A")]);
    set.set_rtk_options(&options);
    assert_eq!(text(&set, "ant1-anttype"), "");
    assert_eq!(set.rtk_options(), (options, Vec::new()));
}

/// The bits of `pos1-tidecorr` and the flags of the tides, both ways. Other bits do
/// nothing.
#[test]
fn the_bits_of_the_tides_go_both_ways() {
    for (bits, flags) in [
        (0, [false, false, false]),
        (1, [true, false, false]),
        (2, [false, true, false]),
        (4, [false, false, true]),
        (7, [true, true, true]),
        (8, [false, false, false]),
        (13, [true, false, true]),
    ] {
        let mut set = OptionSet::default();
        set.set("pos1-tidecorr", &bits.to_string()).unwrap();
        let (options, _) = set.rtk_options();
        let tides = &options.tides;
        assert_eq!([tides.solid, tides.ocean, tides.pole], flags, "{bits}");
        let mut back = OptionSet::default();
        back.set_rtk_options(&options);
        let written = back.get("pos1-tidecorr").map(ToString::to_string);
        assert_eq!(written, Some((bits & 7).to_string()));
    }
}
