//! The signals that stop a command set its flag. A test binary of its own, so the
//! handlers stay out of the other tests.
#![cfg(unix)]

#[path = "../src/signals.rs"]
mod signals;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use signal_hook::consts::{SIGINT, SIGTERM};

#[test]
fn interrupt_and_terminate_set_the_flag_and_do_not_end_the_program() {
    for signal in [SIGINT, SIGTERM] {
        let flag = Arc::new(AtomicBool::new(false));
        signals::stop_on_signals(&flag).expect("handlers");
        signal_hook::low_level::raise(signal).expect("raise");
        assert!(flag.load(Ordering::SeqCst), "signal {signal}");
    }
}
