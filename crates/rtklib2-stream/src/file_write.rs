//! The output side of a file stream: the file name with keywords, the folder, the
//! removal of an old time tag file and the time tag file.
//!
//! Port of the write side of C `openfile_` and of `writefile` (`src/stream.c` lines
//! 591-676 and 888-960). C also swaps the output file at an interval; the port does
//! not (the path option `::S` is refused by [`open_stream`](crate::stream::open_stream)).
//! A failed write gives `Err` and the stream keeps it (KD-S9 of
//! [`stream`](crate::stream)).

use std::fs::File;
use std::io::{self, Write};

use rtklib2_core::time::Time;

use crate::Error;
use crate::file::{create_with_folder, open_name};
use crate::path::FilePath;

/// An output file that is open: its data file.
#[derive(Debug)]
pub(crate) struct OutputFile {
    data: File,
}

impl OutputFile {
    /// Opens the output file of `file` (C `openfile_`, `src/stream.c` lines 613-624,
    /// 669-674).
    ///
    /// The name is `file.path` with the keywords of `keyword_time` (GPS time; line 613).
    /// The folder of the file is made and the file is made or emptied. Without `::T` an
    /// old `<name>.tag` file is removed when it exists.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with the file name when the name cannot be made, or the folder or
    /// the file cannot be made.
    pub(crate) fn open(file: &FilePath, keyword_time: Time) -> Result<OutputFile, Error> {
        let name = open_name(&file.path, keyword_time)?;
        let data = create_with_folder(&name).map_err(|error| Error::Open {
            path: name.clone(),
            error,
        })?;
        if !file.time_tag {
            // C opens the file and removes it; a missing file is the usual case.
            let _ = std::fs::remove_file(format!("{name}.tag"));
        }
        Ok(OutputFile { data })
    }

    /// Writes `bytes` to the data file and gives their count.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.data.write_all(bytes)?;
        Ok(bytes.len())
    }
}
