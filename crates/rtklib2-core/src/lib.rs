//! Core of the Rust rewrite of RTKLIB: time, constants, models, ephemerides, the single
//! point positioning engine and the RTK engine (float solution, forward run).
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
//!   RTKLIB-EX, built with `-O2` on macOS ARM64, makes the same call. There a release
//!   build gives the `.pos` text of the C program in every solution line of the 20
//!   stored RTK runs (a test holds this); a debug build did so in only 3 of them. In a
//!   filter that is badly conditioned (for example RTK with dynamics and 30 s between
//!   epochs) a change in the last bit can change the result by a large amount.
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

pub mod atmos;
pub mod consts;
pub mod coord;
pub mod ephemeris;
pub mod geometry;

pub mod obs;
pub mod sat;
pub mod signal;
pub mod spp;
pub mod time;

pub mod rtk;

pub use error::Error;
