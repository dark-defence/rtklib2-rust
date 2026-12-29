//! Option files: the reader on any bytes, `set` with the text of each value, the
//! writer with sets of both, and engine options that go into a set and back.

use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::rtk::{
    AmbiguityMode, BaselineConstraint, GlonassAmbiguity, RtkIonosphere, RtkMode, RtkOptions,
    RtkTroposphere,
};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{SnrMask, SppIonosphere, SppOptions};
use rtklib2_formats::options::{OptionSet, OptionValue, read_options};
use std::cell::Cell;

/// Pieces of option files, so that the made-up input reaches more than the first
/// check of a line.
const PIECES: [&str; 27] = [
    "\npos1-elmask=",
    "\npos1-exclsats=",
    "\npos1-snrmask_L1=",
    "\npos2-rejionno=",
    "\npos2-rejphase=",
    "\nout-fieldsep=",
    "\nmisc-pppopt=",
    "\npos1-navsys=",
    "\npos1-ionoopt=",
    "=",
    " ",
    "#",
    "\n",
    "\r",
    "\t",
    "\0",
    ",",
    "+",
    "G07",
    "S21",
    "dual",
    "-",
    "0x",
    "1e999",
    "38.5",
    "\u{e9}",
    "\u{85}",
];

fn part() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        2 => prop::collection::vec(any::<u8>(), 0..16),
        8 => prop::sample::select(&PIECES[..]).prop_map(|piece| piece.as_bytes().to_vec()),
    ]
}

#[test]
fn any_bytes_give_a_set_that_takes_its_own_texts() {
    let (notes, taken) = (Cell::new(0_usize), Cell::new(0_usize));
    let strategy = prop::collection::vec(part(), 0..48).prop_map(|parts| parts.concat());
    check(512, 0x0f17, strategy, |bytes| {
        let (read, found) = read_options(&bytes[..]).unwrap();
        notes.set(notes.get() + found.len());
        if read != OptionSet::default() {
            taken.set(taken.get() + 1);
        }
        let mut set = read.clone();
        for (key, value) in read.iter() {
            let text = value.to_string();
            let taken = set.set(key, &text);
            prop_assert!(taken.is_ok(), "{}: {:?}", key, taken);
        }
        prop_assert_eq!(&set, &read);
        reads_back(&read)
    });
    assert!(notes.get() > 100 && taken.get() > 100, "weak input");
}

/// A set that is written and read again is equal and gives no note.
fn reads_back(set: &OptionSet) -> Result<(), TestCaseError> {
    let mut file = Vec::new();
    prop_assert!(set.write(&mut file, "property").is_ok());
    let (read, notes) = read_options(&file[..]).unwrap();
    prop_assert!(notes.is_empty(), "{:?}", notes);
    prop_assert_eq!(&read, set);
    Ok(())
}

/// Characters of made-up texts.
const CHARACTERS: [char; 12] = [
    'a', ' ', '=', ':', ',', '\t', '\r', '\x1b', '"', '\u{85}', '\u{e9}', '\u{fffd}',
];

/// Values to offer to `set` for one key, each kind of value once. `set` takes
/// those that fit the kind of the key.
fn values() -> impl Strategy<Value = Vec<String>> {
    // Any finite bits; the harness takes no rejected value.
    let number = any::<u64>().prop_map(|bits| {
        let number = f64::from_bits(bits);
        if number.is_finite() { number } else { 0.0 }
    });
    let text = prop::collection::vec(prop::sample::select(&CHARACTERS[..]), 0..12);
    let mask = prop::collection::vec(number.clone(), 9);
    let satellites = prop::sample::subsequence(&["G07", "+G30", "R14", "+E14", "S21"][..], 0..5);
    (any::<i32>(), number, 0..10_u8, text, mask, satellites).prop_map(
        |(integer, number, word, text, mask, satellites)| {
            let mask: Vec<String> = mask.iter().map(|level| format!("{level:e}")).collect();
            vec![
                integer.to_string(),
                format!("{number:e}"),
                word.to_string(),
                text.into_iter().collect(),
                mask.join(","),
                satellites.join(" "),
            ]
        },
    )
}

#[test]
fn a_set_of_any_values_is_read_back_from_its_file() {
    let keys: Vec<&str> = OptionSet::default().iter().map(|(key, _)| key).collect();
    let taken = [(); 4].map(|()| Cell::new(0_usize));
    let strategy = prop::collection::vec((0..keys.len(), values()), 0..64);
    check(256, 0x0f18, strategy, |changes| {
        let mut set = OptionSet::default();
        for (key, values) in changes {
            for value in values {
                if set.set(keys[key], &value).is_ok() {
                    let kind = match set.get(keys[key]) {
                        Some(OptionValue::Integer(_)) => 0,
                        Some(OptionValue::Number(_)) => 1,
                        Some(OptionValue::Choice { .. }) => 2,
                        _ => 3,
                    };
                    taken[kind].set(taken[kind].get() + 1);
                }
            }
        }
        reads_back(&set)
    });
    let taken = taken.map(|count| count.get());
    assert!(
        taken.iter().all(|count| *count > 100),
        "weak input: {taken:?}"
    );
}

/// Random words from which one value of the options is drawn after the other.
struct Draw(std::vec::IntoIter<u64>);

impl Draw {
    fn word(&mut self) -> u64 {
        self.0.next().expect("enough words")
    }

    fn flag(&mut self) -> bool {
        self.word() & 1 == 1
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.word() as usize % items.len()]
    }

    /// Any finite number.
    fn number(&mut self) -> f64 {
        let number = f64::from_bits(self.word());
        if number.is_finite() { number } else { 0.5 }
    }

    /// An angle (rad) of at most a few turns, with all its bits.
    fn angle(&mut self) -> f64 {
        const SCALE: f64 = 8.0 / u64::MAX as f64;
        self.word() as f64 * SCALE - 4.0
    }

    /// A count that an option file holds.
    fn count(&mut self) -> u32 {
        self.word() as u32 >> 1
    }

    /// Systems in the order of a list of the set.
    fn systems(&mut self) -> Vec<System> {
        let all = [
            System::Gps,
            System::Glonass,
            System::Galileo,
            System::Qzss,
            System::BeiDou,
            System::Navic,
            System::Sbas,
        ];
        all.into_iter().filter(|_| self.flag()).collect()
    }

    /// Excluded and included satellites, each in the order of the satellites, no
    /// satellite in both.
    fn satellites(&mut self) -> (Vec<Satellite>, Vec<Satellite>) {
        let ids = ["G01", "G32", "R14", "E36", "J02", "C40", "I07", "S20"];
        let mut all: Vec<Satellite> = ids.iter().map(|id| id.parse().unwrap()).collect();
        all.sort();
        let (mut excluded, mut included) = (Vec::new(), Vec::new());
        for satellite in all {
            match self.word() % 3 {
                0 => excluded.push(satellite),
                1 => included.push(satellite),
                _ => {}
            }
        }
        (excluded, included)
    }

    fn mask(&mut self) -> SnrMask {
        let levels = [(); 4].map(|()| [(); 9].map(|()| self.number()));
        SnrMask::try_new(levels).unwrap()
    }
}

fn rtk_options(draw: &mut Draw) -> RtkOptions {
    let mut options = RtkOptions::default();
    options.mode = draw.pick(&[
        RtkMode::Kinematic,
        RtkMode::Static,
        RtkMode::StaticStart,
        RtkMode::Dgps,
        RtkMode::Fixed,
    ]);
    if options.mode == RtkMode::Fixed {
        // Three zeros are read as no position, so the draw is never that.
        let position = [(); 3].map(|()| draw.number());
        let known = position != [0.0; 3];
        options.rover_position = known.then(|| EcefPosition::from_raw(position));
    }
    options.frequencies = draw.pick(&[1, 2, 3, 4]);
    options.systems = draw.systems();
    options.elevation_mask = draw.angle();
    options.dynamics = draw.flag();
    options.tides.solid = draw.flag();
    options.tides.ocean = draw.flag();
    options.tides.pole = draw.flag();
    options.ionosphere = draw.pick(&[
        RtkIonosphere::Off,
        RtkIonosphere::IonoFree,
        RtkIonosphere::Estimate,
    ]);
    options.troposphere = draw.pick(&[
        RtkTroposphere::Model,
        RtkTroposphere::Estimate,
        RtkTroposphere::EstimateGradient,
    ]);
    options.raim = draw.flag();
    options.max_outage = draw.count();
    options.min_lock = draw.word() as i32;
    options.max_age = draw.number();
    options.slip_threshold_gf = Some(draw.number());
    options.slip_threshold_doppler = Some(draw.number().abs()).filter(|&v| v > 0.0);
    options.max_innovation_phase = draw.number();
    options.max_innovation_code = draw.number();
    options.iterations = draw.count();
    options.output_single = draw.flag();
    options.interpolate_base = draw.flag();
    let length = draw.number().abs();
    let line = BaselineConstraint::new(length, draw.number());
    options.baseline = (draw.flag() && length > 0.0).then_some(line);
    options.error_ratio = [(); 4].map(|()| draw.number());
    options.phase_error = draw.number();
    options.phase_error_elevation = draw.number();
    options.phase_error_baseline = draw.number();
    options.snr_max = draw.number();
    options.snr_error = draw.number();
    options.snr_mask = draw.mask();
    options.snr_mask_rover = draw.flag();
    options.snr_mask_base = draw.flag();
    (options.excluded_satellites, options.included_satellites) = draw.satellites();
    options.receiver_error = draw.number();
    options.doppler_error = draw.number();
    options.clock_stability = draw.number();
    options.bias_std = draw.number();
    options.ionosphere_std = draw.number();
    options.troposphere_std = draw.number();
    options.bias_noise = draw.number();
    options.ionosphere_noise = draw.number();
    options.troposphere_noise = draw.number();
    options.acceleration_noise_horizontal = draw.number();
    options.acceleration_noise_vertical = draw.number();
    options.position_variance_limit = draw.number();
    let ambiguity = &mut options.ambiguity;
    ambiguity.mode = draw.pick(&[
        AmbiguityMode::Off,
        AmbiguityMode::Continuous,
        AmbiguityMode::Instantaneous,
    ]);
    ambiguity.glonass = draw.pick(&[GlonassAmbiguity::Off, GlonassAmbiguity::On]);
    ambiguity.beidou = draw.flag();
    ambiguity.filter_new_satellites = draw.flag();
    ambiguity.ratio_threshold = draw.number();
    ambiguity.ratio_threshold_min = draw.number();
    ambiguity.ratio_threshold_max = draw.number();
    ambiguity.elevation_mask = draw.angle();
    ambiguity.min_fixed_satellites = draw.count();
    ambiguity.min_drop_pairs = draw.count();
    ambiguity.min_fixed_epochs = draw.count();
    options
}

fn spp_options(draw: &mut Draw) -> SppOptions {
    let mut options = SppOptions::default();
    options.elevation_mask = draw.angle();
    options.systems = draw.systems();
    options.raim = draw.flag();
    options.phase_error = draw.number();
    options.phase_error_elevation = draw.number();
    options.error_ratio = draw.number();
    options.snr_max = draw.number();
    options.snr_error = draw.number();
    options.receiver_error = draw.number();
    options.doppler_error = draw.number();
    options.ionosphere = draw.pick(&[SppIonosphere::Broadcast, SppIonosphere::BroadcastQzss]);
    let mask = draw.mask();
    options.snr_mask = draw.flag().then_some(mask);
    (options.excluded_satellites, options.included_satellites) = draw.satellites();
    options
}

/// Words that one value of each kind of options needs at most.
const WORDS: usize = 160;

fn read_again(set: &OptionSet) -> OptionSet {
    let mut file = Vec::new();
    set.write(&mut file, "property").unwrap();
    read_options(&file[..]).unwrap().0
}

/// The angle read from a set differs from the one that went into it in its last
/// bit at most.
fn near(read: f64, angle: f64) -> bool {
    read.to_bits().abs_diff(angle.to_bits()) <= 1
}

/// The generator draws no number that is not finite and no count above
/// `i32::MAX`: a file cannot hold them, so the set keeps its value of the key.
#[test]
fn engine_options_come_back_from_a_written_set() {
    let strategy = prop::collection::vec(any::<u64>(), WORDS);
    check(256, 0x0f19, strategy, |words| {
        let mut draw = Draw(words.into_iter());
        let options = rtk_options(&mut draw);
        let mut set = OptionSet::default();
        set.set_rtk_options(&options);
        let (mut read, unsupported) = read_again(&set).rtk_options();
        prop_assert_eq!(unsupported, vec![]);
        prop_assert!(near(read.elevation_mask, options.elevation_mask));
        read.elevation_mask = options.elevation_mask;
        let mask = options.ambiguity.elevation_mask;
        prop_assert!(near(read.ambiguity.elevation_mask, mask));
        read.ambiguity.elevation_mask = mask;
        prop_assert_eq!(read, options);
        Ok(())
    });
}

#[test]
fn single_point_options_come_back_from_a_written_set() {
    let strategy = prop::collection::vec(any::<u64>(), WORDS);
    check(256, 0x0f1a, strategy, |words| {
        let options = spp_options(&mut Draw(words.into_iter()));
        let mut set = OptionSet::default();
        set.set_spp_options(&options);
        let (mut read, unsupported) = read_again(&set).spp_options();
        prop_assert_eq!(unsupported, vec![]);
        prop_assert!(near(read.elevation_mask, options.elevation_mask));
        read.elevation_mask = options.elevation_mask;
        prop_assert_eq!(read, options);
        Ok(())
    });
}
