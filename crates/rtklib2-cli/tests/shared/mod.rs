//! Shared folder and binary helpers of the command tests.

use std::process::Command;

mod temp_dir;
pub use temp_dir::TempDir;

/// The built program `rtklib2`.
pub fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rtklib2"))
}
