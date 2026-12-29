//! Core of the Rust rewrite of RTKLIB: time, constants, models, ephemerides, the single
//! point positioning engine and the RTK engine (float and fixed solutions).
//!
//! This crate does no file or network input or output.
//!
//! # Features
//!
//! * `std` (default): the crate uses the math of `std`. The checks against the
//!   stored output of the C program use this math. They compare within the bounds
//!   that each test states, not bit for bit. The last bits of a result come from the
//!   math library of the target, so they can differ between targets. On macOS and iOS
//!   they also depend on the optimization: an optimized build takes the sine and the
//!   cosine of one angle from one call of the system library (`__sincos_stret`), whose
//!   sine can differ in the last bit from the one of `sin`. So a debug build and a
//!   release build can give results that differ in the last bits. The C program
//!   RTKLIB-EX, built with `-O2` on macOS ARM64, makes the same call. With default `std`
//!   math on macOS ARM64, release tests require every solution line of all stored RTK
//!   float runs with broadcast ephemeris but two to equal the whole stored C `.pos` text.
//!   This check excludes the headers. Two runs use separate checks. In `multi_dop`, the changed choice of
//!   reference satellite can alter deviation digits. In `gps_iflc`, the changed
//!   ionosphere-free variance and bias units move positions and deviations. The position
//!   check for this run allows 0.15 m per axis from C. Its deviations are only printed
//!   as information. See [`rtk`] for the known differences and
//!   `crates/rtklib2-formats/tests/rtk_reference.rs` for current checks and bounds.
//!   These tests check how closely the port agrees with C. They do not measure position
//!   accuracy. Matching-line counts in debug and on other targets are printed as
//!   information. No whole-line assertion applies there.
//! * `libm`: the crate builds without `std`. It needs `alloc` and takes the float
//!   functions from the crate `libm`. When `std` and `libm` are both on, the `std`
//!   math is used. The results of the `libm` path can differ in the last bits from
//!   the `std` path. The tests of the core run on this path on the CI hosts.
//!
//! One of the two features must be on: with neither of them, the crate does not compile.
//!
//! # Embedded targets
//!
//! With `--no-default-features --features libm` the crate builds for
//! `thumbv7em-none-eabihf` (Cortex-M4F and Cortex-M7). CI checks that it builds
//! for this target. Nothing runs there: "builds for" does not say that the code
//! runs on a device or that the results are right there.

//! # Differences from RTKLIB-EX
//!
//! In this crate "C" and "RTKLIB-EX" mean RTKLIB-EX 2.5.1 (commit 62d4677), the C
//! library that this crate ports. A label such as `KD-RK12` (module documentation of
//! [`rtk`]) marks a known difference. The pages [differences](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/differences.md) and
//! [fixed C defects](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/fixed-c-defects.md)
//! list each label with its place in the C source.
//!
//! # Start here
//!
//! Use [`time`] and [`coord`] for time scales and coordinate values, [`sat`], [`signal`]
//! and [`obs`] for measurements, then [`ephemeris::Navigation`] for broadcast records.
//! [`spp::Spp::solve`] computes Single. [`rtk`] has a runnable Single and Float example.
//! [`ppp`] computes a precise point position with one receiver.
//! [`corrections`] holds the corrections of satellite orbits, clocks and biases from a
//! stream; the engines take those of orbit and clock from a store in the navigation data
//! ([`ephemeris::EphemerisSource`]). [`post::process`] runs one of these engines over all epochs: RTK forward, backward or
//! combined, single point always forward. [`atmos`] supplies atmosphere models.
//! [`geoid`] gives the height of the geoid above the ellipsoid. [`geometry`] gives
//! range, look angles and DOP. [`earth`] gives the Earth rotation matrix and sun and
//! moon positions, [`tides`] the tide displacement of a station. [`lambda`] solves the
//! integer least squares step of carrier phase ambiguities. [`precise`] holds precise orbits and clocks, [`attitude`]
//! the phase wind-up of a satellite. [`consts`] defines physical constants. [`Error`] describes
//! failed inputs and solves. Values retain their source frame and epoch. Caller must
//! supply compatible data. [`antenna`] corrects ranges for the antenna of a receiver.
//!
#![doc(html_root_url = "https://docs.rs/rtklib2-core/0.3.0")]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
// Library code outside tests does not call unwrap, expect, panic! or a print macro:
// callers give it bytes from outside.
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr
    )
)]
// New code uses core and alloc where they have the item (build without std).
#![warn(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::alloc_instead_of_core
)]
#![cfg_attr(not(any(feature = "std", test)), no_std)]

#[cfg(not(any(feature = "std", feature = "libm")))]
compile_error!(
    "rtklib2-core needs the feature `std` (default) or the feature `libm`: \
     use `--features libm` together with `--no-default-features` to build without `std`"
);

extern crate alloc;

mod error;
mod math;

pub mod antenna;
pub mod atmos;
pub mod attitude;
pub mod consts;
pub mod coord;
pub mod corrections;
pub mod earth;
pub mod ephemeris;
pub mod geoid;
pub mod geometry;
pub mod lambda;

pub mod obs;
pub mod post;
pub mod ppp;
pub mod precise;
pub mod sat;
pub mod signal;
pub mod spp;
pub mod tides;
pub mod time;

pub mod rtk;

pub use error::Error;
