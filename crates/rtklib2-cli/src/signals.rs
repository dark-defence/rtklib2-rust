//! The signals that end a command.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag::register;

/// Sets `stop` on `SIGINT` and `SIGTERM`; the signal does not end the program then. On
/// Windows, Ctrl-C gives `SIGINT`. Other signals keep their action.
pub(crate) fn stop_on_signals(stop: &Arc<AtomicBool>) -> std::io::Result<()> {
    register(SIGINT, Arc::clone(stop))?;
    register(SIGTERM, Arc::clone(stop))?;
    Ok(())
}
