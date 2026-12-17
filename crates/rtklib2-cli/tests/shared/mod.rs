//! Shared folder and binary helpers of the command tests.

use std::path::PathBuf;
use std::process::Command;

/// A folder of the test under the temporary folder, removed at the end.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(test: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("rtklib2-cli-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The built program `rtklib2`.
pub fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rtklib2"))
}
