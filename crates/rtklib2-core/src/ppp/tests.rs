//! Tests of the PPP engine with made-up input. The stored runs of the C program are compared
//! in `crates/rtklib2-formats/tests/ppp_reference.rs`.

use super::*;
use crate::earth::EarthOrientationTable;

/// Options that [`Ppp::new`] takes.
fn options() -> PppOptions {
    PppOptions {
        ionosphere: PppIonosphere::IonoFree,
        ..PppOptions::default()
    }
}

/// The error of [`Ppp::new`] for the options of [`options`] after `change`.
fn refused(change: impl Fn(&mut PppOptions)) -> Option<Error> {
    let mut o = options();
    change(&mut o);
    Ppp::new(o).err()
}

/// Each option that the engine does not have, and each value that is not valid. The list is
/// the one of the rustdoc of [`Ppp::new`].
#[test]
fn options_that_are_not_valid_or_not_there_are_refused() {
    assert_eq!(refused(|_| ()), None);
    let invalid: [fn(&mut PppOptions); 14] = [
        |o| o.ionosphere = PppIonosphere::Broadcast,
        |o| o.ionosphere = PppIonosphere::Estimate,
        |o| o.ephemeris = EphemerisSource::Precise,
        |o| o.ephemeris = EphemerisSource::CorrectedAntenna,
        |o| o.antenna_variation = true,
        |o| o.tides.solid = true,
        |o| o.tides.ocean = true,
        |o| o.tides.pole = true,
        |o| o.frequencies = 0,
        |o| o.frequencies = 5,
        |o| o.bias_noise = -1.0,
        |o| o.position_noise = f64::NAN,
        |o| o.elevation_mask = f64::INFINITY,
        |o| o.mode = PppMode::Fixed(EcefPosition::from_raw([f64::NAN, 0.0, 0.0])),
    ];
    for (index, change) in invalid.into_iter().enumerate() {
        assert_eq!(refused(change), Some(Error::InvalidOptions), "case {index}");
    }
    let zeros = |o: &mut PppOptions| o.mode = PppMode::Fixed(EcefPosition::from_raw([0.0; 3]));
    assert_eq!(refused(zeros), Some(Error::RoverPositionUnknown));
    // values of an orientation table without a tide are not read
    let table = |o: &mut PppOptions| o.tides.earth_orientation = EarthOrientationTable::default();
    assert_eq!(refused(table), None);
    for frequencies in 1..=4 {
        let mut o = options();
        o.frequencies = frequencies;
        assert!(Ppp::new(o).is_ok());
    }
}

/// The defaults are those of RTKLIB-EX (its option defaults, read in the source).
#[test]
fn the_defaults_are_those_of_c() {
    let o = PppOptions::default();
    assert_eq!(
        (o.mode, o.ionosphere),
        (PppMode::Kinematic, PppIonosphere::Broadcast)
    );
    assert_eq!(o.troposphere, PppTroposphere::Saastamoinen);
    assert_eq!((o.frequencies, o.max_outage, o.dynamics), (2, 20, true));
    assert_eq!(o.elevation_mask, 15.0_f64.to_radians());
    assert_eq!(o.error_ratio, [300.0; 4]);
    assert_eq!((o.phase_error, o.phase_error_elevation), (0.003, 0.003));
    assert_eq!((o.bias_noise, o.troposphere_noise), (1e-4, 1e-4));
    assert_eq!(o.ionosphere_noise, 1e-3);
    assert_eq!(
        (
            o.acceleration_noise_horizontal,
            o.acceleration_noise_vertical
        ),
        (0.1, 0.01)
    );
    assert_eq!((o.position_variance_limit, o.position_noise), (0.25, 0.0));
    assert_eq!((o.max_innovation_phase, o.max_innovation_code), (5.0, 30.0));
    assert_eq!(o.slip_threshold_gf, Some(0.05));
}
