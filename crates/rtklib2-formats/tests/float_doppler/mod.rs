//! The Doppler as RTKLIB-EX holds it: in single precision (known difference K8, point 7, of
//! `rtklib2_formats::rinex::obs`). A test file uses it as `mod float_doppler;`.

use rtklib2_core::obs::ObsEpoch;

/// Casts each Doppler of `epochs` to `f32` and back, and returns the number of values that
/// this changes.
pub fn cast_dopplers(epochs: &mut [ObsEpoch]) -> usize {
    let mut changed = 0;
    let signals = epochs
        .iter_mut()
        .flat_map(|epoch| epoch.satellites.iter_mut())
        .flat_map(|sat| sat.signals.iter_mut());
    for signal in signals {
        let cast = signal.doppler.map(|doppler| f64::from(doppler as f32));
        changed += usize::from(cast != signal.doppler);
        signal.doppler = cast;
    }
    changed
}
