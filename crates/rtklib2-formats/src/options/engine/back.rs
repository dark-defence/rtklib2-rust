// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The options of the positioning engines as values of an option set.

use super::{BASE, MASK_KEYS, NAVSYS_BITS, OptionSet, STATES, State};
use crate::options::table::TABLE;
use crate::options::{row_of, slot, value};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SnrMask, SppOptions};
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

    /// Sets the keys of the options of the single point solution, and `pos1-posmode` to
    /// `single`: the way back from [`OptionSet::spp_options`].
    ///
    /// `pos1-ionoopt` becomes `brdc` and `pos1-tropopt` `saas`, which is what the
    /// single point solution does.
    /// With no SNR mask `pos1-snrmask_r` becomes `off` and the levels stay.
    pub fn set_spp_options(&mut self, options: &SppOptions) {
        self.reset_keys_without_field();
        self.put("pos1-posmode", "single");
        self.put("pos1-ionoopt", "brdc");
        self.put("pos1-tropopt", "saas");
        self.put("pos1-elmask", degrees(options.elevation_mask));
        self.put_systems(&options.systems);
        self.switch("pos1-posopt5", options.raim);
        self.put("stats-errphase", options.phase_error);
        self.put("stats-errphaseel", options.phase_error_elevation);
        self.put("stats-eratio1", options.error_ratio);
        self.put("stats-snrmax", options.snr_max);
        self.put("stats-errsnr", options.snr_error);
        self.put("stats-errrcv", options.receiver_error);
        self.switch("pos1-snrmask_r", options.snr_mask.is_some());
        if let Some(mask) = &options.snr_mask {
            self.put_mask(mask);
        }
        self.put_satellites(&options.excluded_satellites, &options.included_satellites);
    }

    /// Sets the position of the base antenna: `ant2-postype` `xyz` and the three
    /// coordinates (m) as they are. [`OptionSet::base_position`] gives the position
    /// back, except the centre of the Earth, which an option file reads as no position.
    pub fn set_base_position(&mut self, position: &EcefPosition) {
        self.put(BASE.form, "xyz");
        for (key, coordinate) in BASE.numbers.into_iter().zip(position.into_array()) {
            self.put(key, coordinate);
        }
    }
}
