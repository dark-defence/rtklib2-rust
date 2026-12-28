use super::*;
use crate::coord::EcefPosition;
use crate::ephemeris::{Ephemeris, GroupDelay, Navigation};
use crate::obs::{ObsEpoch, SatObs, SignalObs};
use crate::sat::Satellite;
use crate::signal::Code;
use crate::spp::{SnrMask, SolutionStatus};
use crate::time::Time;
use alloc::vec;
use core::f64::consts::PI;

/// Every default is the RTKLIB-EX default. Source: RTKLIB-EX source, read.
#[test]
fn default_options_equal_the_c_defaults() {
    let o = RtkOptions::default();
    assert_eq!(o.mode, RtkMode::Kinematic);
    assert_eq!(o.frequencies, 2);
    // GPS, GLONASS, Galileo, BeiDou: the order has no meaning
    assert_eq!(o.systems.len(), 4);
    for system in [
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::BeiDou,
    ] {
        assert!(o.systems.contains(&system));
    }
    assert_eq!(o.elevation_mask, 15.0 * (PI / 180.0));
    assert!(o.dynamics);
    assert_eq!(o.ionosphere, RtkIonosphere::Off);
    assert_eq!(o.troposphere, RtkTroposphere::Model);
    assert!(!o.raim);
    assert_eq!(o.max_outage, 20);
    assert_eq!(o.min_lock, 0);
    assert_eq!(o.max_age, 30.0);
    assert_eq!(o.slip_threshold_gf, Some(0.05));
    assert_eq!(o.slip_threshold_doppler, None);
    assert_eq!(o.max_innovation_phase, 5.0);
    assert_eq!(o.max_innovation_code, 30.0);
    assert_eq!(o.iterations, 1);
    assert!(!o.output_single);
    assert!(!o.interpolate_base);
    assert_eq!(o.baseline, None);
    assert_eq!(o.error_ratio, [300.0; 4]);
    assert_eq!(o.phase_error, 0.003);
    assert_eq!(o.phase_error_elevation, 0.003);
    assert_eq!(o.phase_error_baseline, 0.0);
    assert_eq!(o.snr_max, 52.0);
    assert_eq!(o.snr_error, 0.0);
    assert_eq!(o.snr_mask, SnrMask::default());
    assert!(!o.snr_mask_rover);
    assert!(!o.snr_mask_base);
    assert_eq!(o.excluded_satellites, []);
    assert_eq!(o.included_satellites, []);
    assert_eq!(o.receiver_error, 0.0);
    assert_eq!(o.clock_stability, 5e-12);
    assert_eq!(o.bias_std, 30.0);
    assert_eq!(o.ionosphere_std, 0.03);
    assert_eq!(o.troposphere_std, 0.3);
    assert_eq!(o.bias_noise, 1e-4);
    assert_eq!(o.ionosphere_noise, 1e-3);
    assert_eq!(o.troposphere_noise, 1e-4);
    assert_eq!(o.acceleration_noise_horizontal, 1e-1);
    assert_eq!(o.acceleration_noise_vertical, 1e-2);
    assert_eq!(o.position_variance_limit, 0.25);
    assert_eq!(o.ambiguity, AmbiguityOptions::default());
}

/// The default is accepted.
#[test]
fn validate_accepts_the_default() {
    assert_eq!(RtkOptions::default().validate(), Ok(()));
    let edge = RtkOptions {
        frequencies: 4,
        baseline: Some(BaselineConstraint::new(10.0, 0.0)),
        slip_threshold_doppler: Some(0.0),
        elevation_mask: -0.1,
        ..RtkOptions::default()
    };
    assert_eq!(edge.validate(), Ok(()));
}

fn rejects(change: impl FnOnce(&mut RtkOptions)) {
    let mut o = RtkOptions::default();
    change(&mut o);
    assert_eq!(o.validate(), Err(Error::InvalidOptions));
}

/// The values of a hold that are not negative refuse a negative value, and each refuses a
/// value that is not finite; the mask of the hold may be negative.
#[test]
fn validate_checks_the_values_of_a_hold() {
    for value in [f64::NAN, f64::INFINITY, -0.1] {
        rejects(|o| o.ambiguity.hold_variance = value);
        rejects(|o| o.ambiguity.hold_gain = value);
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        rejects(|o| o.ambiguity.hold_elevation_mask = value);
    }
    let mut options = RtkOptions::default();
    options.ambiguity.hold_variance = 0.0;
    options.ambiguity.hold_gain = 0.0;
    options.ambiguity.hold_elevation_mask = -0.1;
    assert_eq!(options.validate(), Ok(()));
}

/// The variance and the noise of the GLONASS bias refuse a negative value, and each
/// value of it refuses one that is not finite; the start value may be negative.
#[test]
fn validate_checks_the_values_of_the_glonass_bias() {
    for value in [f64::NAN, f64::INFINITY, -0.1] {
        rejects(|o| o.ambiguity.glonass_bias_variance = value);
        rejects(|o| o.ambiguity.glonass_bias_noise = value);
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        rejects(|o| o.ambiguity.glonass_bias = value);
    }
    let mut options = RtkOptions::default();
    options.ambiguity.glonass_bias = -0.1;
    options.ambiguity.glonass_bias_variance = 0.0;
    options.ambiguity.glonass_bias_noise = 0.0;
    assert_eq!(options.validate(), Ok(()));
}

/// The defaults of the GLONASS bias. Source: RTKLIB-EX source, read.
#[test]
fn default_glonass_bias_values_equal_the_c_defaults() {
    let ambiguity = RtkOptions::default().ambiguity;
    assert_eq!(ambiguity.glonass_bias, 0.0);
    assert_eq!(ambiguity.glonass_bias_variance, 1e-9);
    assert_eq!(ambiguity.glonass_bias_noise, 1e-5);
}

/// The defaults of a hold. Source: RTKLIB-EX source, read.
#[test]
fn default_hold_values_equal_the_c_defaults() {
    let ambiguity = RtkOptions::default().ambiguity;
    assert_eq!(ambiguity.hold_variance, 0.1);
    assert_eq!(ambiguity.hold_gain, 0.01);
    assert_eq!(ambiguity.min_hold_pairs, 5);
    assert_eq!(ambiguity.hold_elevation_mask, 0.0);
}

/// Zero frequencies.
#[test]
fn validate_rejects_zero_frequencies() {
    rejects(|o| o.frequencies = 0);
}

/// Five frequencies.
#[test]
fn validate_rejects_five_frequencies() {
    rejects(|o| o.frequencies = 5);
}

/// Zero iterations.
#[test]
fn validate_rejects_zero_iterations() {
    rejects(|o| o.iterations = 0);
}

/// A nan elevation mask.
#[test]
fn validate_rejects_a_nan_elevation_mask() {
    rejects(|o| o.elevation_mask = f64::NAN);
}

/// An infinite snr max.
#[test]
fn validate_rejects_an_infinite_snr_max() {
    rejects(|o| o.snr_max = f64::INFINITY);
}

/// A nan max age.
#[test]
fn validate_rejects_a_nan_max_age() {
    rejects(|o| o.max_age = f64::NAN);
}

/// An infinite bias std.
#[test]
fn validate_rejects_an_infinite_bias_std() {
    rejects(|o| o.bias_std = f64::INFINITY);
}

/// A nan error ratio.
#[test]
fn validate_rejects_a_nan_error_ratio() {
    rejects(|o| o.error_ratio[3] = f64::NAN);
}

/// A nan gf threshold.
#[test]
fn validate_rejects_a_nan_gf_threshold() {
    rejects(|o| o.slip_threshold_gf = Some(f64::NAN));
}

/// An infinite baseline length.
#[test]
fn validate_rejects_an_infinite_baseline_length() {
    rejects(|o| o.baseline = Some(BaselineConstraint::new(f64::INFINITY, 1.0)));
}

/// A negative bias std.
#[test]
fn validate_rejects_a_negative_bias_std() {
    rejects(|o| o.bias_std = -1.0);
}

/// A negative ionosphere std.
#[test]
fn validate_rejects_a_negative_ionosphere_std() {
    rejects(|o| o.ionosphere_std = -1.0);
}

/// A negative troposphere std.
#[test]
fn validate_rejects_a_negative_troposphere_std() {
    rejects(|o| o.troposphere_std = -1.0);
}

/// A negative bias noise.
#[test]
fn validate_rejects_a_negative_bias_noise() {
    rejects(|o| o.bias_noise = -1e-4);
}

/// A negative ionosphere noise.
#[test]
fn validate_rejects_a_negative_ionosphere_noise() {
    rejects(|o| o.ionosphere_noise = -1e-4);
}

/// A negative troposphere noise.
#[test]
fn validate_rejects_a_negative_troposphere_noise() {
    rejects(|o| o.troposphere_noise = -1e-4);
}

/// A negative horizontal acceleration noise.
#[test]
fn validate_rejects_a_negative_horizontal_acceleration_noise() {
    rejects(|o| o.acceleration_noise_horizontal = -0.1);
}

/// A negative vertical acceleration noise.
#[test]
fn validate_rejects_a_negative_vertical_acceleration_noise() {
    rejects(|o| o.acceleration_noise_vertical = -0.1);
}

/// A negative error ratio.
#[test]
fn validate_rejects_a_negative_error_ratio() {
    rejects(|o| o.error_ratio[2] = -300.0);
}

/// A negative position variance limit.
#[test]
fn validate_rejects_a_negative_position_variance_limit() {
    rejects(|o| o.position_variance_limit = -0.25);
}

/// The defaults of the integer search are those of RTKLIB-EX: fix-and-hold, also for
/// GLONASS.
#[test]
fn default_ambiguity_options() {
    let a = AmbiguityOptions::default();
    assert_eq!(a.mode, AmbiguityMode::FixAndHold);
    assert_eq!(a.glonass, GlonassAmbiguity::FixAndHold);
    assert!(!a.beidou);
    assert!(a.filter_new_satellites);
    assert_eq!(a.ratio_threshold, 3.0);
    assert_eq!(a.ratio_threshold_min, 3.0);
    assert_eq!(a.ratio_threshold_max, 3.0);
    assert_eq!(a.elevation_mask, 0.0);
    assert_eq!(a.min_fixed_satellites, 4);
    assert_eq!(a.min_drop_pairs, 10);
    assert_eq!(a.min_fixed_epochs, 20);
}

/// NaN, infinity and a negative number are refused in each ratio; the mask of the search
/// may be negative but not infinite.
#[test]
fn validate_rejects_bad_ambiguity_numbers() {
    for bad in [f64::NAN, f64::INFINITY, -1.0] {
        rejects(|o| o.ambiguity.ratio_threshold = bad);
        rejects(|o| o.ambiguity.ratio_threshold_min = bad);
        rejects(|o| o.ambiguity.ratio_threshold_max = bad);
    }
    rejects(|o| o.ambiguity.elevation_mask = f64::NAN);
    rejects(|o| o.ambiguity.elevation_mask = f64::INFINITY);
}

/// A threshold of 0, a lowest value above the highest and a negative mask are accepted.
#[test]
fn validate_accepts_the_edges_of_the_ambiguity_options() {
    let mut options = RtkOptions::default();
    options.ambiguity.ratio_threshold = 0.0;
    options.ambiguity.ratio_threshold_min = 5.0;
    options.ambiguity.ratio_threshold_max = 2.0;
    options.ambiguity.elevation_mask = -0.1;
    assert_eq!(options.validate(), Ok(()));
}

/// A negative max age.
#[test]
fn validate_rejects_a_negative_max_age() {
    rejects(|o| o.max_age = -30.0);
}

/// A negative phase innovation limit.
#[test]
fn validate_rejects_a_negative_phase_innovation_limit() {
    rejects(|o| o.max_innovation_phase = -5.0);
}

/// A negative code innovation limit.
#[test]
fn validate_rejects_a_negative_code_innovation_limit() {
    rejects(|o| o.max_innovation_code = -30.0);
}

/// A negative phase error.
#[test]
fn validate_rejects_a_negative_phase_error() {
    rejects(|o| o.phase_error = -0.003);
}

/// A negative phase error elevation.
#[test]
fn validate_rejects_a_negative_phase_error_elevation() {
    rejects(|o| o.phase_error_elevation = -0.003);
}

/// A negative phase error baseline.
#[test]
fn validate_rejects_a_negative_phase_error_baseline() {
    rejects(|o| o.phase_error_baseline = -1.0);
}

/// A negative snr error.
#[test]
fn validate_rejects_a_negative_snr_error() {
    rejects(|o| o.snr_error = -1.0);
}

/// A receiver error factor that is below 0 or not a number.
#[test]
fn validate_rejects_a_bad_receiver_error() {
    rejects(|o| o.receiver_error = -1.0);
    rejects(|o| o.receiver_error = f64::NAN);
}

/// The Doppler error may be 0 or below, as RTKLIB-EX uses it, but it must be finite.
#[test]
fn validate_takes_any_finite_doppler_error() {
    for doppler_error in [0.0, -1.0] {
        let options = RtkOptions {
            doppler_error,
            ..RtkOptions::default()
        };
        assert_eq!(options.validate(), Ok(()), "{doppler_error}");
    }
    rejects(|o| o.doppler_error = f64::NAN);
    rejects(|o| o.doppler_error = f64::INFINITY);
    rejects(|o| o.doppler_error = f64::NEG_INFINITY);
}

/// A negative clock stability.
#[test]
fn validate_rejects_a_negative_clock_stability() {
    rejects(|o| o.clock_stability = -5e-12);
}

/// A negative gf threshold.
#[test]
fn validate_rejects_a_negative_gf_threshold() {
    rejects(|o| o.slip_threshold_gf = Some(-0.05));
}

/// A negative doppler threshold.
#[test]
fn validate_rejects_a_negative_doppler_threshold() {
    rejects(|o| o.slip_threshold_doppler = Some(-1.0));
}

/// A negative baseline length.
#[test]
fn validate_rejects_a_negative_baseline_length() {
    rejects(|o| o.baseline = Some(BaselineConstraint::new(-1.0, 1.0)));
}

/// A negative baseline sigma.
#[test]
fn validate_rejects_a_negative_baseline_sigma() {
    rejects(|o| o.baseline = Some(BaselineConstraint::new(1.0, -1.0)));
}

/// A negative infinity in a field that may be negative.
#[test]
fn validate_rejects_a_negative_infinite_elevation_mask() {
    rejects(|o| o.elevation_mask = f64::NEG_INFINITY);
}

/// A negative error ratio of the first frequency.
#[test]
fn validate_rejects_a_negative_error_ratio_of_the_first_frequency() {
    rejects(|o| o.error_ratio[0] = -300.0);
}

/// `Rtk::new` takes the default options and, each one alone, the baseline constraint and
/// the base interpolation; the new view of a fresh engine is empty. It still rejects an
/// invalid option (`validate` runs first).
#[test]
fn new_accepts_the_baseline_constraint_and_the_base_interpolation() {
    assert!(Rtk::new(RtkOptions::default()).is_ok());
    let accepted = |change: &dyn Fn(&mut RtkOptions)| {
        let mut options = RtkOptions::default();
        change(&mut options);
        assert!(Rtk::new(options).is_ok());
    };
    accepted(&|o| o.baseline = Some(BaselineConstraint::new(10.0, 0.1)));
    accepted(&|o| o.interpolate_base = true);
    let options = RtkOptions {
        baseline: Some(BaselineConstraint::new(10.0, 0.1)),
        interpolate_base: true,
        ..RtkOptions::default()
    };
    assert!(Rtk::new(options).unwrap().baseline_residuals().is_empty());
    let invalid = RtkOptions {
        frequencies: 0,
        ..RtkOptions::default()
    };
    assert_eq!(Rtk::new(invalid).unwrap_err(), Error::InvalidOptions);
}

/// `Rtk::new` takes the ionosphere-free combination with 1, 2 and 3 frequencies
/// (RTKLIB-EX takes every ionosphere option). Source: RTKLIB-EX source, read.
#[test]
fn new_accepts_the_ionosphere_free_combination() {
    for frequencies in 1..=3 {
        let options = RtkOptions {
            frequencies,
            ionosphere: RtkIonosphere::IonoFree,
            ..RtkOptions::default()
        };
        assert!(Rtk::new(options).is_ok(), "{frequencies}");
    }
}

/// `Rtk::new` takes both estimated troposphere options, as RTKLIB-EX takes every
/// troposphere option. Source: RTKLIB-EX source, read.
#[test]
fn new_accepts_the_estimated_troposphere() {
    for troposphere in [RtkTroposphere::Estimate, RtkTroposphere::EstimateGradient] {
        let options = RtkOptions {
            troposphere,
            ..RtkOptions::default()
        };
        assert!(Rtk::new(options).is_ok(), "{troposphere:?}");
    }
}

/// `Rtk::new` takes the estimated ionosphere, as RTKLIB-EX takes every ionosphere
/// option. Source: RTKLIB-EX source, read.
#[test]
fn new_accepts_the_estimated_ionosphere() {
    let options = RtkOptions {
        ionosphere: RtkIonosphere::Estimate,
        ..RtkOptions::default()
    };
    assert!(Rtk::new(options).is_ok());
}

/// `Rtk::options` gives the options of `new`.
#[test]
fn options_gives_the_options_of_new() {
    let options = RtkOptions {
        dynamics: false,
        ..RtkOptions::default()
    };
    let rtk = Rtk::new(options.clone()).unwrap();
    assert_eq!(rtk.options(), &options);
    assert!(rtk.events().is_empty());
}

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

/// `satellites()` gives the state `Ionosphere` of a satellite as `Some`; a state
/// set to 0.0 with `set_zero` and a track without the state give `None`. Source: RTKLIB-EX
/// source, read.
#[test]
fn satellites_gives_the_ionosphere_state() {
    let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
    let (outage, lock) = (rtk.options.max_outage, rtk.options.min_lock);
    let (g05, g06, g07) = (gps(5), gps(6), gps(7));
    for satellite in [g05, g06, g07] {
        rtk.tracks.track_mut(satellite, 1, outage, lock);
    }
    rtk.states.init(StateKey::Ionosphere(g05), 0.00390625, 0.25);
    rtk.states.init(StateKey::Ionosphere(g06), 0.5, 0.25);
    rtk.states.set_zero(StateKey::Ionosphere(g06));
    let views = rtk.satellites();
    let values: Vec<Option<f64>> = views.iter().map(|v| v.ionosphere).collect();
    assert_eq!(values, [Some(0.00390625), None, None]);
}

/// `satellites()`: each field is the one that RTKLIB-EX prints in the `$SAT` line of its
/// solution status: the order of the satellites, the angles as `Some` only when known,
/// the slip bits `slip & (LLI_SLIP|LLI_HALFC)`, `None` for a zero SNR, a zero bias and a
/// zero bias variance, and a bias of 0 (`set_zero`) that keeps its variance (`bias` `None`,
/// `bias_variance` `Some`). Source: RTKLIB-EX source, read.
#[test]
fn satellites_maps_each_track_as_c_prints_it() {
    let mut rtk = Rtk::new(RtkOptions {
        frequencies: 2,
        ..RtkOptions::default()
    })
    .unwrap();
    let (outage, lock) = (rtk.options.max_outage, rtk.options.min_lock);
    let (g05, g20) = (gps(5), gps(20));
    rtk.tracks.track_mut(g20, 2, outage, lock);
    let track = rtk.tracks.track_mut(g05, 2, outage, lock);
    track.spp_valid = true;
    track.azel = Some([1.0, 0.5]);
    track.slip = [0b1100_0011, 0b0000_0010, 0, 0];
    track.snr_rover = [0.0, 45.25, 0.0, 0.0];
    track.code_residual[0] = Some(0.5);
    track.lock[0] = -3;
    track.outage[1] = 7;
    track.slip_count[0] = 2;
    track.reject_count[1] = 1;
    rtk.states.init(StateKey::Bias(0, g05), 1.5, 0.25);
    rtk.states.init(StateKey::Bias(1, g05), 2.0, 4.0);
    rtk.states.set_zero(StateKey::Bias(1, g05));

    let views = rtk.satellites();
    let order: Vec<Satellite> = views.iter().map(|v| v.satellite).collect();
    assert_eq!(order, [g05, g20]);
    assert!(views.iter().all(|v| v.frequencies.len() == 2));
    assert!(views.iter().all(|v| v.ionosphere.is_none()));
    let a = &views[0];
    assert!(a.spp_valid);
    assert_eq!((a.azimuth, a.elevation), (Some(1.0), Some(0.5)));
    let (f0, f1) = (&a.frequencies[0], &a.frequencies[1]);
    assert_eq!((f0.slip, f1.slip), (3, 2));
    assert_eq!((f0.snr_rover, f1.snr_rover), (None, Some(45.25)));
    assert_eq!((f0.bias, f1.bias), (Some(1.5), None));
    assert_eq!(
        (f0.bias_variance, f1.bias_variance),
        (Some(0.25), Some(4.0))
    );
    assert_eq!(f0.code_residual, Some(0.5));
    assert_eq!(f0.phase_residual, None);
    assert_eq!((f0.lock, f1.lock), (-3, 0));
    assert_eq!((f0.outage, f1.outage), (0, 7));
    assert_eq!((f0.slip_count, f1.slip_count), (2, 0));
    assert_eq!((f0.reject_count, f1.reject_count), (0, 1));
    assert!(!f0.valid && !f1.valid);
    let b = &views[1];
    assert!(!b.spp_valid);
    assert_eq!((b.azimuth, b.elevation), (None, None));
    assert!(
        b.frequencies
            .iter()
            .all(|f| f.bias.is_none() && f.bias_variance.is_none())
    );
}

/// With the ionosphere-free combination each satellite has one `FrequencyStatus`, the
/// one of slot 0 with the bias state of slot 0 (in m); without it each satellite has
/// one for every used frequency. Source: RTKLIB-EX source, read.
#[test]
fn satellites_has_one_frequency_with_the_ionosphere_free_combination() {
    for (ionosphere, count) in [(RtkIonosphere::IonoFree, 1), (RtkIonosphere::Off, 2)] {
        let mut rtk = Rtk::new(RtkOptions {
            frequencies: 2,
            ionosphere,
            ..RtkOptions::default()
        })
        .unwrap();
        let (outage, lock) = (rtk.options.max_outage, rtk.options.min_lock);
        let g05 = gps(5);
        rtk.tracks.track_mut(g05, 2, outage, lock);
        rtk.states.init(StateKey::Bias(0, g05), 1734651.875, 900.0);
        rtk.states.init(StateKey::Bias(1, g05), 2.5, 4.0);
        let views = rtk.satellites();
        assert_eq!(views[0].frequencies.len(), count, "{ionosphere:?}");
        assert_eq!(views[0].frequencies[0].bias, Some(1734651.875));
        assert_eq!(views[0].frequencies[0].bias_variance, Some(900.0));
    }
}

/// A new engine has empty views; the position block is `Some` after `init` of the three
/// position states and the other blocks stay `None`.
#[test]
fn a_new_engine_has_empty_views() {
    let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
    assert!(rtk.satellites().is_empty());
    assert!(rtk.double_differences().is_empty());
    let empty = RtkStates {
        position: None,
        velocity: None,
        acceleration: None,
        troposphere: [None, None],
        glonass_bias: [None, None],
    };
    assert_eq!(rtk.states(), empty);
    for (i, value) in [1.0, 2.0, 3.0].into_iter().enumerate() {
        rtk.states.init(StateKey::Position(i), value, 1.0);
    }
    let states = rtk.states();
    assert_eq!(
        states.position.map(EcefPosition::into_array),
        Some([1.0, 2.0, 3.0])
    );
    assert_eq!(
        (states.velocity, states.acceleration, states.troposphere),
        (None, None, [None, None])
    );
}

#[test]
fn states_view_keeps_raw_position_bits() {
    const BITS: [u64; 3] = [
        0x8000_0000_0000_0000,
        0x7ff8_1234_5678_9abc,
        0xfff0_0000_0000_0000,
    ];
    let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
    assert!(rtk.states().position.is_none());
    for (i, bits) in BITS.iter().copied().enumerate().skip(1) {
        rtk.states
            .init(StateKey::Position(i), f64::from_bits(bits), 1.0);
    }
    assert!(rtk.states().position.is_none());
    rtk.states
        .init(StateKey::Position(0), f64::from_bits(BITS[0]), 1.0);
    let position = rtk.states().position.expect("first position state held");
    assert_eq!(position.into_array().map(f64::to_bits), BITS);
    rtk.states.init(StateKey::Position(0), 0.0, 0.0);
    assert!(rtk.states().position.is_none());
}

/// The troposphere of a receiver is `Some([x0, x1, x2])` when its zenith wet delay
/// state is held, and `None` otherwise; a gradient that is not held is 0.0. Source:
/// RTKLIB-EX source, read.
#[test]
fn states_view_gives_the_troposphere_states() {
    let mut rtk = Rtk::new(RtkOptions::default()).unwrap();
    assert_eq!(rtk.states().troposphere, [None, None]);
    // a gradient without the zenith wet delay does not make the view
    rtk.states
        .init(StateKey::Troposphere(Receiver::Base, 1), 0.5, 1.0);
    assert_eq!(rtk.states().troposphere, [None, None]);
    rtk.states
        .init(StateKey::Troposphere(Receiver::Rover, 0), 0.125, 1.0);
    assert_eq!(rtk.states().troposphere, [Some([0.125, 0.0, 0.0]), None]);
    // all six keys, with different values: the order is zenith, north, east
    for (receiver, base) in [(Receiver::Rover, 0.25), (Receiver::Base, 0.75)] {
        for (k, value) in [base, base + 0.0625, base + 0.125].into_iter().enumerate() {
            rtk.states
                .init(StateKey::Troposphere(receiver, k), value, 1.0);
        }
    }
    assert_eq!(
        rtk.states().troposphere,
        [Some([0.25, 0.3125, 0.375]), Some([0.75, 0.8125, 0.875])]
    );
}

/// An antenna with a delta or a phase center that is not finite, or with a slot above 3, is
/// refused, for the rover and for the base. Source: the rule of the options.
#[test]
fn validate_rejects_a_bad_antenna() {
    use crate::antenna::{PhaseCenter, ReceiverAntenna, VARIATION_VALUES};
    use crate::coord::EnuVector;
    let center = |slot, offset: f64, value: f64| PhaseCenter {
        slot,
        offset: EnuVector::from_raw([0.0, offset, 0.0]),
        variation: [value; VARIATION_VALUES],
    };
    let bad = [
        ReceiverAntenna {
            delta: EnuVector::from_raw([0.0, 0.0, f64::NAN]),
            ..ReceiverAntenna::default()
        },
        with_center(center(0, f64::INFINITY, 0.0)),
        with_center(center(1, 0.0, f64::NAN)),
        with_center(center(4, 0.0, 0.0)),
    ];
    for antenna in bad {
        rejects(|o| o.antenna_rover = antenna.clone());
        rejects(|o| o.antenna_base = antenna.clone());
    }
    let good = RtkOptions {
        antenna_base: with_center(center(3, 0.1, 0.001)),
        ..RtkOptions::default()
    };
    assert_eq!(good.validate(), Ok(()));
}

fn with_center(center: crate::antenna::PhaseCenter) -> crate::antenna::ReceiverAntenna {
    crate::antenna::ReceiverAntenna {
        phase_centers: alloc::vec![center],
        ..crate::antenna::ReceiverAntenna::default()
    }
}

/// An epoch with one GPS record that has a pseudorange of `pseudorange` m.
fn one_record(pseudorange: f64) -> ObsEpoch {
    let satellite = Satellite::new(System::Gps, 1).expect("a satellite");
    let mut signal = SignalObs::new(Code::L1C);
    signal.pseudorange = Some(pseudorange);
    ObsEpoch {
        time: Time::from_gps_week(2300, 10.0).expect("a time"),
        satellites: vec![SatObs {
            satellite,
            signals: vec![signal],
        }],
        code_selection: None,
    }
}

/// The documentation of `Rtk::processed_time`, case by case. Without navigation data there
/// is no single point position: with dynamics the call goes on to the relative step and
/// the time is that of the rover, without dynamics it ends before.
#[test]
fn processed_time_is_given_for_an_epoch_that_reached_the_relative_step() {
    let nav = Navigation::new(Vec::new(), None);
    let base = EcefPosition::from_raw([4.0e6, 3.0e6, 3.7e6]);
    let rover = one_record(2.1e7);
    let none = ObsEpoch {
        satellites: Vec::new(),
        ..rover.clone()
    };
    let mut rtk = Rtk::new(RtkOptions::default()).expect("options");
    assert_eq!(rtk.processed_time(), None, "before the first call");
    let processed = |rtk: &mut Rtk| {
        // The step itself ends with an error: there is no base record.
        let error = rtk.solve(&rover, &none, &base, &nav).expect_err("no base");
        assert_eq!(error, Error::NoBaseObservations);
        assert_eq!(rtk.processed_time(), Some(rover.time));
    };
    processed(&mut rtk);
    let empty = rtk.solve(&none, &none, &base, &nav);
    assert_eq!(empty, Err(Error::NoObservations));
    assert_eq!(rtk.processed_time(), None, "no record of the systems");
    processed(&mut rtk);
    let bad = rtk.solve(&one_record(f64::NAN), &none, &base, &nav);
    assert_eq!(bad, Err(Error::NotFinite));
    assert_eq!(rtk.processed_time(), None, "a value that is not finite");

    let options = RtkOptions {
        dynamics: false,
        ..RtkOptions::default()
    };
    let mut rtk = Rtk::new(options).expect("options");
    assert!(rtk.solve(&rover, &rover, &base, &nav).is_err());
    assert_eq!(rtk.processed_time(), None, "no position and no dynamics");
}

/// Made-up circular GPS orbits and ranges of one time, GPS L1, those of the example of the
/// module documentation of `rtklib2_core::rtk`: a rover and a base epoch with the
/// satellites of `picked`, places in the list of that example.
fn orbit_epochs(picked: &[usize]) -> (ObsEpoch, ObsEpoch, Navigation) {
    let time = Time::from_gps_week(2300, 0.0).expect("a time");
    // ascending node (rad), mean anomaly (rad), base range (m), rover range (m)
    let inputs = [
        (0.0, -1.0, 23729004.071619, 23729013.123425),
        (0.0, 1.0, 23728865.363996, 23728856.312326),
        (-0.9, -0.5, 25100746.988286, 25100758.100586),
        (-0.9, 0.5, 22193453.682535, 22193457.568590),
        (0.9, -0.5, 22193441.582558, 22193437.696777),
        (0.9, 0.5, 25100636.637409, 25100625.525183),
        (0.0, 0.0, 20181986.000304, 20181986.000431),
        (0.5, 0.0, 21184611.715012, 21184605.704349),
    ];
    let empty = ObsEpoch {
        time,
        satellites: Vec::new(),
        code_selection: None,
    };
    let (mut rover, mut base) = (empty.clone(), empty);
    let mut records = Vec::new();
    let wavelength = 299_792_458.0 / 1_575_420_000.0;
    for &index in picked {
        let (node, anomaly, base_range, rover_range) = inputs[index];
        let satellite = gps((index + 1) as u8);
        records.push(Ephemeris {
            satellite,
            iode: 1,
            iodc: 1,
            sva: 0,
            svh: 0,
            week: 2300,
            code: 0,
            flag: 0,
            toe: time,
            toc: time,
            ttr: time,
            a: 26_560_000.0,
            e: 0.0,
            i0: 1.0,
            omg0: node,
            omg: 0.0,
            m0: anomaly,
            deln: 0.0,
            omgd: 0.0,
            idot: 0.0,
            crc: 0.0,
            crs: 0.0,
            cuc: 0.0,
            cus: 0.0,
            cic: 0.0,
            cis: 0.0,
            toes: 0.0,
            fit: 0.0,
            f0: 0.0,
            f1: 0.0,
            f2: 0.0,
            group_delay: GroupDelay::Tgd(0.0),
        });
        for (epoch, range) in [(&mut base, base_range), (&mut rover, rover_range)] {
            epoch.satellites.push(SatObs {
                satellite,
                signals: vec![SignalObs {
                    pseudorange: Some(range),
                    phase: Some(range / wavelength + 100.0 + index as f64),
                    snr: Some(45.0),
                    ..SignalObs::new(Code::L1C)
                }],
            });
        }
    }
    (rover, base, Navigation::new(records, None))
}

/// The base position of [`orbit_epochs`] (ECEF, m).
const ORBIT_BASE: [f64; 3] = [6_378_137.0, 0.0, 0.0];

fn one_frequency(mode: RtkMode, dynamics: bool) -> Rtk {
    let options = RtkOptions {
        mode,
        dynamics,
        frequencies: 1,
        ..RtkOptions::default()
    };
    Rtk::new(options).expect("options")
}

/// The `Dgps` mode, with the integer search on (the default): status `Dgps`, no ratio
/// and no search, no phase row and no bias state, and no lock or outage count. Source:
/// the RTKLIB-EX rule (source read).
#[test]
fn dgps_solves_with_codes_only() {
    let (rover, base, nav) = orbit_epochs(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let base_position = EcefPosition::from_raw(ORBIT_BASE);
    // two of the eight satellites are below the elevation mask in both modes
    let mut kinematic = one_frequency(RtkMode::Kinematic, false);
    let used = kinematic.solve(&rover, &base, &base_position, &nav);
    assert_eq!(used.expect("a solution").satellites, 6);
    let mut rtk = one_frequency(RtkMode::Dgps, false);
    for _ in 0..3 {
        let solution = rtk.solve(&rover, &base, &base_position, &nav);
        let solution = solution.expect("a solution");
        assert_eq!(solution.status, SolutionStatus::Dgps);
        assert_eq!(solution.ratio, None);
        assert_eq!(solution.satellites, 6);
        assert!(rtk.ambiguity_attempts().is_empty());
        let rows = rtk.double_differences();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.kind == ResidualKind::Code));
        for satellite in rtk.satellites() {
            for f in satellite.frequencies {
                assert_eq!((f.bias, f.lock, f.outage, f.slip), (None, 0, 0, 0));
            }
        }
    }
}

/// Four satellites give 3 code double differences, below the least number of 4; the
/// kinematic mode has 3 phase rows too and solves. With three satellites both modes end
/// with the same error, with and without dynamics.
#[test]
fn dgps_needs_four_code_double_differences() {
    let base_position = EcefPosition::from_raw(ORBIT_BASE);
    let (rover, base, nav) = orbit_epochs(&[0, 1, 6, 7]);
    let mut rtk = one_frequency(RtkMode::Dgps, false);
    let result = rtk.solve(&rover, &base, &base_position, &nav);
    assert_eq!(result, Err(Error::TooFewDoubleDifferences { count: 3 }));
    let mut rtk = one_frequency(RtkMode::Kinematic, false);
    assert!(rtk.solve(&rover, &base, &base_position, &nav).is_ok());

    let (rover, base, nav) = orbit_epochs(&[0, 6, 7]);
    for dynamics in [false, true] {
        let solve = |mode| one_frequency(mode, dynamics).solve(&rover, &base, &base_position, &nav);
        let dgps = solve(RtkMode::Dgps);
        assert!(dgps.is_err(), "{dynamics}");
        assert_eq!(dgps, solve(RtkMode::Kinematic), "{dynamics}");
    }
}

/// The fixed mode needs a rover position: `None` and three zeros are not known. A value
/// that is not finite is not valid in any mode, as every other number of the options
/// (known difference K15 of the module documentation of `rtklib2_core::rtk`).
#[test]
fn the_fixed_mode_needs_a_rover_position() {
    let new = |mode, position: Option<[f64; 3]>| {
        let options = RtkOptions {
            mode,
            rover_position: position.map(EcefPosition::from_raw),
            ..RtkOptions::default()
        };
        Rtk::new(options).err()
    };
    let unknown = Some(Error::RoverPositionUnknown);
    assert_eq!(new(RtkMode::Fixed, None), unknown);
    assert_eq!(new(RtkMode::Fixed, Some([0.0; 3])), unknown);
    assert_eq!(new(RtkMode::Fixed, Some([0.0, 0.0, 6.4e6])), None);
    let bad = Some([f64::NAN, 0.0, 6.4e6]);
    assert_eq!(new(RtkMode::Fixed, bad), Some(Error::InvalidOptions));
    assert_eq!(new(RtkMode::Kinematic, bad), Some(Error::InvalidOptions));
    assert_eq!(new(RtkMode::Kinematic, Some([0.0; 3])), None);
}

/// The fixed mode gives the given position, also with dynamics, where there is no velocity
/// state. The given position is the one of the example of the module documentation.
/// Source: the RTKLIB-EX rule (source read).
#[test]
fn the_fixed_mode_solves_at_the_given_position() {
    let (rover, base, nav) = orbit_epochs(&[0, 1, 2, 3, 4, 5, 6, 7]);
    let base_position = EcefPosition::from_raw(ORBIT_BASE);
    let known = EcefPosition::from_raw([6_378_137.0, 10.0, 5.0]);
    let options = RtkOptions {
        mode: RtkMode::Fixed,
        rover_position: Some(known),
        frequencies: 1,
        ..RtkOptions::default()
    };
    let mut rtk = Rtk::new(options).expect("options");
    for _ in 0..2 {
        let solution = rtk.solve(&rover, &base, &base_position, &nav);
        let solution = solution.expect("a solution");
        for (got, expected) in solution.position.as_array().iter().zip(known.as_array()) {
            assert!((got - expected).abs() < 1e-3, "{got} {expected}");
        }
        assert_eq!(rtk.states().velocity, None);
        let velocity = solution.velocity.expect("the filter velocity");
        assert_eq!(velocity.ecef, [0.0; 3]);
        assert_eq!(velocity.covariance, [[0.0; 3]; 3]);
    }
}

/// Ocean loading values that are not finite are refused, for rover and base.
#[test]
fn new_refuses_ocean_loading_that_is_not_finite() {
    let loading = |amplitude: f64, phase: f64| {
        Some(crate::tides::OceanLoading {
            amplitudes_m: [[amplitude; 3]; crate::tides::CONSTITUENTS],
            phases_deg: [[phase; 3]; crate::tides::CONSTITUENTS],
        })
    };
    for bad in [loading(f64::NAN, 0.0), loading(0.0, f64::INFINITY)] {
        for rover in [true, false] {
            let mut options = RtkOptions::default();
            let place = if rover {
                &mut options.ocean_loading_rover
            } else {
                &mut options.ocean_loading_base
            };
            place.clone_from(&bad);
            assert_eq!(Rtk::new(options).unwrap_err(), Error::InvalidOptions);
        }
    }
    let options = RtkOptions {
        ocean_loading_rover: loading(0.01, 20.0),
        ..RtkOptions::default()
    };
    assert!(Rtk::new(options).is_ok());
}
