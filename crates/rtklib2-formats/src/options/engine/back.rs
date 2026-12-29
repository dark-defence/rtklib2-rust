// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The options of the positioning engines as values of an option set.

use super::{
    BASE, BASE_ANTENNA, MASK_KEYS, NAVSYS_BITS, OptionSet, PositionKeys, ROVER, ROVER_ANTENNA,
    STATES, State, TIDE_OCEAN, TIDE_POLE, TIDE_SOLID,
};
use crate::options::table::TABLE;
use crate::options::{row_of, slot, value};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::EphemerisSource;
use rtklib2_core::rtk::{
    AmbiguityMode, GlonassAmbiguity, RtkIonosphere, RtkMode, RtkOptions, RtkTroposphere,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SnrMask, SppIonosphere, SppOptions};
use std::fmt;

/// Significant decimal digits that give each `f64` back.
const FULL_DIGITS: usize = 17;

/// The angle (degrees) that a file holds for an angle of the options (rad): the one with
/// the fewest digits whose value in radians has the same bits, else the nearest one.
fn degrees(radians: f64) -> f64 {
    let degrees = radians.to_degrees();
    let same = |candidate: &f64| candidate.to_radians().to_bits() == radians.to_bits();
    (0..FULL_DIGITS)
        .filter_map(|digits| format!("{degrees:.digits$e}").parse().ok())
        .chain([degrees.next_down(), degrees.next_up()])
        .find(same)
        .unwrap_or(degrees)
}

impl OptionSet {
    /// Sets a key to a value of the options. A value that an option file cannot hold
    /// (a number that is not finite, a count out of the range of the key) leaves the
    /// key as it is.
    fn put(&mut self, key: &str, value: impl fmt::Display) {
        // The refusal is the rule above.
        let _ = self.set(key, &value.to_string());
    }

    fn switch(&mut self, key: &str, on: bool) {
        self.put(key, if on { "on" } else { "off" });
    }

    fn put_systems(&mut self, systems: &[System]) {
        let mask: i32 = NAVSYS_BITS
            .iter()
            .filter(|(system, _)| systems.contains(system))
            .map(|&(_, bit)| bit)
            .sum();
        self.put("pos1-navsys", mask);
    }

    /// A satellite in both lists is excluded, so it is written without `+`.
    fn put_satellites(&mut self, excluded: &[Satellite], included: &[Satellite]) {
        // Of the words of one satellite the last one counts.
        let words: Vec<String> = included
            .iter()
            .map(|satellite| format!("+{satellite}"))
            .chain(excluded.iter().map(Satellite::to_string))
            .collect();
        let (list, _) = value::satellites(words.join(" ").as_bytes());
        if let Some(row) = row_of("pos1-exclsats") {
            self.values[slot(row)] = super::OptionValue::Text(list);
        }
    }

    fn put_mask(&mut self, mask: &SnrMask) {
        for (key, row) in MASK_KEYS.into_iter().zip(mask.levels()) {
            let levels: Vec<String> = row.iter().map(f64::to_string).collect();
            self.put(key, levels.join(","));
        }
    }

    /// The keys with no field get their defaults.
    fn reset_keys_without_field(&mut self) {
        for (key, state) in &STATES {
            if let (State::NoField(_), Some(row)) = (state, row_of(key)) {
                self.values[slot(row)] = value::default_value(&TABLE[row]);
            }
        }
    }

    /// The word of `pos1-sateph`; a later variant has no word here.
    fn put_ephemeris(&mut self, source: EphemerisSource) {
        match source {
            EphemerisSource::Broadcast => self.put("pos1-sateph", "brdc"),
            EphemerisSource::Precise => self.put("pos1-sateph", "precise"),
            EphemerisSource::CorrectedAntenna => self.put("pos1-sateph", "brdc+ssrapc"),
            EphemerisSource::CorrectedMass => self.put("pos1-sateph", "brdc+ssrcom"),
            _ => {}
        }
    }

    /// Sets the keys of the options of the single point solution, and `pos1-posmode` to
    /// `single`: the way back from [`OptionSet::spp_options`].
    ///
    /// The rules are those of [`OptionSet::set_rtk_options`]. `pos1-ionoopt` becomes
    /// the word of [`SppOptions::ionosphere`] (`brdc` or `qzs-brdc`) and `pos1-tropopt`
    /// `saas`, which is what the single point solution does. With no SNR mask
    /// `pos1-snrmask_r` becomes `off` and the levels stay.
    pub fn set_spp_options(&mut self, options: &SppOptions) {
        self.reset_keys_without_field();
        self.put("pos1-posmode", "single");
        match options.ionosphere {
            SppIonosphere::Broadcast => self.put("pos1-ionoopt", "brdc"),
            SppIonosphere::BroadcastQzss => self.put("pos1-ionoopt", "qzs-brdc"),
            // A later variant has no word here.
            _ => {}
        }
        self.put("pos1-tropopt", "saas");
        self.put("pos1-elmask", degrees(options.elevation_mask));
        self.put_systems(&options.systems);
        self.switch("pos1-posopt5", options.raim);
        self.put_ephemeris(options.ephemeris);
        self.put("stats-errphase", options.phase_error);
        self.put("stats-errphaseel", options.phase_error_elevation);
        self.put("stats-eratio1", options.error_ratio);
        self.put("stats-snrmax", options.snr_max);
        self.put("stats-errsnr", options.snr_error);
        self.put("stats-errrcv", options.receiver_error);
        self.put("stats-errdoppler", options.doppler_error);
        self.switch("pos1-snrmask_r", options.snr_mask.is_some());
        if let Some(mask) = &options.snr_mask {
            self.put_mask(mask);
        }
        self.put_satellites(&options.excluded_satellites, &options.included_satellites);
    }

    /// Sets the keys of the options of the RTK engine: the way back from
    /// [`OptionSet::rtk_options`].
    ///
    /// Each key that has a field gets the value of the field. The rover position is
    /// written in the mode `fixed` only, as `ant1-postype` `xyz` and three coordinates
    /// (m); with no position the three are 0. A key with no field that
    /// decides what an engine can do gets the value that stands for the engine:
    /// `pos1-soltype` `forward`, and empty
    /// antenna types, receiver options and code bias file. All other keys
    /// stay: those of the solution file, the positions, those of precise point
    /// positioning.
    ///
    /// [`OptionSet::rtk_options`] then gives equal options, and a list that can hold
    /// keys of the positions only, with these limits:
    ///
    /// - In the other modes than `fixed` the rover position is not written, and the keys of
    ///   the rover position stay as they are.
    /// - The file holds angles in degrees: an angle can differ in its last bit.
    /// - The phase centers of the antennas have no place in a file, which holds the
    ///   name of an antenna type: the deltas are written, the types stay empty.
    /// - `pos1-tidecorr` is the sum of the bits of the tides that are on. The Earth
    ///   orientation records and the ocean loading values have no place in a file, which
    ///   holds paths: `file-eopfile` and `file-blqfile` stay.
    /// - The order of systems and satellites, and repeated ones, are not kept. A
    ///   satellite in both lists is excluded.
    /// - Values that do the same become one: `slip_threshold_gf` `None` is read as
    ///   `Some(0.0)`, `slip_threshold_doppler` of 0 or less as `None`, a `baseline` of
    ///   length 0 or less as `None`.
    /// - A value that an option file cannot hold leaves its key as it is: a number that
    ///   is not finite, a number of frequencies outside 1 to 4, a count above the
    ///   largest 32-bit number with a sign, and a variant of a mode that has no word.
    ///
    /// ```
    /// use rtklib2_core::rtk::RtkOptions;
    /// use rtklib2_formats::options::OptionSet;
    ///
    /// let mut options = RtkOptions::default();
    /// options.elevation_mask = 10.0_f64.to_radians();
    /// let mut set = OptionSet::default();
    /// set.set_rtk_options(&options);
    /// assert_eq!(set.rtk_options(), (options, Vec::new()));
    /// assert_eq!(set.get("pos1-elmask").map(ToString::to_string), Some("10".into()));
    /// ```
    pub fn set_rtk_options(&mut self, options: &RtkOptions) {
        self.reset_keys_without_field();
        match options.mode {
            RtkMode::Kinematic => self.put("pos1-posmode", "kinematic"),
            RtkMode::Static => self.put("pos1-posmode", "static"),
            RtkMode::StaticStart => self.put("pos1-posmode", "static-start"),
            RtkMode::Dgps => self.put("pos1-posmode", "dgps"),
            RtkMode::Fixed => {
                self.put("pos1-posmode", "fixed");
                // Three zeros are read as no position.
                let zero = EcefPosition::from_raw([0.0; 3]);
                let rover = options.rover_position.as_ref().unwrap_or(&zero);
                self.put_position(&ROVER, rover);
            }
            // A later variant has no word here.
            _ => {}
        }
        match options.ionosphere {
            RtkIonosphere::Off => self.put("pos1-ionoopt", "brdc"),
            RtkIonosphere::IonoFree => self.put("pos1-ionoopt", "dual-freq"),
            RtkIonosphere::Estimate => self.put("pos1-ionoopt", "est-stec"),
            _ => {}
        }
        match options.troposphere {
            RtkTroposphere::Model => self.put("pos1-tropopt", "saas"),
            RtkTroposphere::Estimate => self.put("pos1-tropopt", "est-ztd"),
            RtkTroposphere::EstimateGradient => self.put("pos1-tropopt", "est-ztdgrad"),
            _ => {}
        }
        self.put("pos1-frequency", options.frequencies);
        self.put_systems(&options.systems);
        self.put("pos1-elmask", degrees(options.elevation_mask));
        self.switch("pos1-dynamics", options.dynamics);
        self.switch("pos1-posopt5", options.raim);
        self.put_ephemeris(options.ephemeris);
        self.switch("pos1-posopt2", options.antenna_variation);
        let tides = &options.tides;
        let bits = i32::from(tides.solid) * TIDE_SOLID
            + i32::from(tides.ocean) * TIDE_OCEAN
            + i32::from(tides.pole) * TIDE_POLE;
        self.put("pos1-tidecorr", bits);
        for (keys, antenna) in [
            (&ROVER_ANTENNA, &options.antenna_rover),
            (&BASE_ANTENNA, &options.antenna_base),
        ] {
            for (key, delta) in keys.delta.into_iter().zip(antenna.delta.into_array()) {
                self.put(key, delta);
            }
        }
        self.put("pos2-aroutcnt", options.max_outage);
        self.put("pos2-arlockcnt", options.min_lock);
        self.put("pos2-maxage", options.max_age);
        self.put("pos2-slipthres", options.slip_threshold_gf.unwrap_or(0.0));
        self.put(
            "pos2-dopthres",
            options.slip_threshold_doppler.unwrap_or(0.0),
        );
        self.put("pos2-rejphase", options.max_innovation_phase);
        self.put("pos2-rejcode", options.max_innovation_code);
        self.put("pos2-niter", options.iterations);
        self.switch("out-outsingle", options.output_single);
        self.switch("misc-timeinterp", options.interpolate_base);
        let baseline = options.baseline.map(|line| (line.length, line.sigma));
        let (length, sigma) = baseline.unwrap_or_default();
        self.put("pos2-baselen", length);
        self.put("pos2-basesig", sigma);
        let ratios = [
            "stats-eratio1",
            "stats-eratio2",
            "stats-eratio5",
            "stats-eratio6",
        ];
        for (key, ratio) in ratios.into_iter().zip(options.error_ratio) {
            self.put(key, ratio);
        }
        self.put("stats-errphase", options.phase_error);
        self.put("stats-errphaseel", options.phase_error_elevation);
        self.put("stats-errphasebl", options.phase_error_baseline);
        self.put("stats-snrmax", options.snr_max);
        self.put("stats-errsnr", options.snr_error);
        self.put_mask(&options.snr_mask);
        self.switch("pos1-snrmask_r", options.snr_mask_rover);
        self.switch("pos1-snrmask_b", options.snr_mask_base);
        self.put_satellites(&options.excluded_satellites, &options.included_satellites);
        self.put("stats-errrcv", options.receiver_error);
        self.put("stats-errdoppler", options.doppler_error);
        self.put("stats-clkstab", options.clock_stability);
        self.put("stats-stdbias", options.bias_std);
        self.put("stats-stdiono", options.ionosphere_std);
        self.put("stats-stdtrop", options.troposphere_std);
        self.put("stats-prnbias", options.bias_noise);
        self.put("stats-prniono", options.ionosphere_noise);
        self.put("stats-prntrop", options.troposphere_noise);
        self.put("stats-prnaccelh", options.acceleration_noise_horizontal);
        self.put("stats-prnaccelv", options.acceleration_noise_vertical);
        self.put("pos2-arthres1", options.position_variance_limit);
        self.put_ambiguity(options);
    }

    fn put_ambiguity(&mut self, options: &RtkOptions) {
        let ambiguity = &options.ambiguity;
        match ambiguity.mode {
            AmbiguityMode::Off => self.put("pos2-armode", "off"),
            AmbiguityMode::Continuous => self.put("pos2-armode", "continuous"),
            AmbiguityMode::Instantaneous => self.put("pos2-armode", "instantaneous"),
            AmbiguityMode::FixAndHold => self.put("pos2-armode", "fix-and-hold"),
            _ => {}
        }
        match ambiguity.glonass {
            GlonassAmbiguity::Off => self.put("pos2-gloarmode", "off"),
            GlonassAmbiguity::On => self.put("pos2-gloarmode", "on"),
            GlonassAmbiguity::AutoCalibration => self.put("pos2-gloarmode", "autocal"),
            GlonassAmbiguity::FixAndHold => self.put("pos2-gloarmode", "fix-and-hold"),
            _ => {}
        }
        self.switch("pos2-bdsarmode", ambiguity.beidou);
        self.switch("pos2-arfilter", ambiguity.filter_new_satellites);
        self.put("pos2-arthres", ambiguity.ratio_threshold);
        self.put("pos2-arthresmin", ambiguity.ratio_threshold_min);
        self.put("pos2-arthresmax", ambiguity.ratio_threshold_max);
        self.put("pos2-arelmask", degrees(ambiguity.elevation_mask));
        self.put("pos2-minfixsats", ambiguity.min_fixed_satellites);
        self.put("pos2-mindropsats", ambiguity.min_drop_pairs);
        self.put("pos2-arminfix", ambiguity.min_fixed_epochs);
        self.put("pos2-varholdamb", ambiguity.hold_variance);
        self.put("pos2-gainholdamb", ambiguity.hold_gain);
        self.put("pos2-minholdsats", ambiguity.min_hold_pairs);
        self.put("pos2-elmaskhold", degrees(ambiguity.hold_elevation_mask));
        self.put("pos2-arthres2", ambiguity.glonass_bias);
        self.put("pos2-arthres3", ambiguity.glonass_bias_variance);
        self.put("pos2-arthres4", ambiguity.glonass_bias_noise);
    }

    /// Sets the position of the base antenna: `ant2-postype` `xyz` and the three
    /// coordinates (m) as they are. [`OptionSet::base_position`] gives the position
    /// back, except the centre of the Earth, which an option file reads as no position.
    pub fn set_base_position(&mut self, position: &EcefPosition) {
        self.put_position(&BASE, position);
    }

    fn put_position(&mut self, keys: &PositionKeys, position: &EcefPosition) {
        self.put(keys.form, "xyz");
        for (key, coordinate) in keys.numbers.into_iter().zip(position.into_array()) {
            self.put(key, coordinate);
        }
    }
}

#[cfg(test)]
mod tests;
