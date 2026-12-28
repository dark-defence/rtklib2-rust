// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! Files of products that an option names with a path: a path with key words of time and
//! `*`, and the Earth orientation (ERP) files of it.
//!
//! [`product_paths`] gives the files of such a path, [`read_earth_orientation`] reads the
//! ERP files of it into one table.

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::BufReader;

use rtklib2_core::earth::{EarthOrientationRecord, EarthOrientationTable};
use rtklib2_core::time::Time;
use rtklib2_formats::erp::read_erp;
use rtklib2_formats::keywords::{KeywordValues, replace_keywords};

use crate::patterns::{ExpandError, expand};

/// The extensions of an ERP file.
const ERP_EXTENSIONS: [&str; 2] = [".erp", ".ERP"];

/// Why a path gives no list of files.
#[derive(Debug)]
#[non_exhaustive]
pub enum ProductError {
    /// A matched file name is not UTF-8.
    Name(ExpandError),
}

impl fmt::Display for ProductError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProductError::Name(error) => error.fmt(f),
        }
    }
}

impl Error for ProductError {}

impl From<ExpandError> for ProductError {
    fn from(error: ExpandError) -> ProductError {
        ProductError::Name(error)
    }
}

/// The files of `path`: its key words of time replaced by those of `start`, then the files
/// that [`expand`] lists for it (`*` in the file name part), whose last extension, the text
/// from the last point of the path on, holds one of `extensions`.
///
/// `%r` and `%b` stay. Without `start` the key words of time stay too, so the path matches
/// no file of such a name.
///
/// ```
/// use rtklib2_stream::product_files::product_paths;
///
/// assert!(product_paths("no-such-folder/*.erp", None, &[".erp"])?.is_empty());
/// # Ok::<(), rtklib2_stream::product_files::ProductError>(())
/// ```
///
/// # Errors
///
/// [`ProductError::Name`] for a matched name that is not UTF-8.
pub fn product_paths(
    path: &str,
    start: Option<Time>,
    extensions: &[&str],
) -> Result<Vec<String>, ProductError> {
    let mut values = KeywordValues::default();
    values.time = start;
    // It fails only for a key word of time without a time.
    let name = replace_keywords(path, &values).unwrap_or_else(|_| path.to_owned());
    let mut paths = expand(&name)?;
    paths.retain(|path| {
        path.rfind('.').is_some_and(|at| {
            let extension = &path[at..];
            extensions.iter().any(|word| extension.contains(word))
        })
    });
    Ok(paths)
}

/// The Earth orientation values of the ERP files of a path.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct EarthOrientationFiles {
    /// The records of all files that were read.
    pub table: EarthOrientationTable,
    /// The files that were read, in the order of their names.
    pub paths: Vec<String>,
    /// The file that stopped the reading, and why. The files after it are not read.
    pub failed: Option<(String, String)>,
}

/// Reads the ERP files of `path`, as [`product_paths`] lists them with the extensions
/// `.erp` and `.ERP`, and joins their records.
///
/// The first file that cannot be read ends the list; the records of the files before it
/// stay, and it is named in [`EarthOrientationFiles::failed`].
///
/// # Errors
///
/// [`ProductError::Name`] for a matched name that is not UTF-8.
pub fn read_earth_orientation(
    path: &str,
    start: Option<Time>,
) -> Result<EarthOrientationFiles, ProductError> {
    Ok(read_files(product_paths(path, start, &ERP_EXTENSIONS)?))
}

fn read_records(path: &str) -> Result<Vec<EarthOrientationRecord>, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let records = read_erp(BufReader::new(file)).map_err(|error| error.to_string())?;
    // The table takes finite values only.
    EarthOrientationTable::try_new(records.clone()).map_err(|error| error.to_string())?;
    Ok(records)
}

fn read_files(paths: Vec<String>) -> EarthOrientationFiles {
    let mut records = Vec::new();
    let mut read = Vec::new();
    let mut failed = None;
    for path in paths {
        match read_records(&path) {
            Ok(more) => {
                records.extend(more);
                read.push(path);
            }
            Err(reason) => {
                failed = Some((path, reason));
                break;
            }
        }
    }
    EarthOrientationFiles {
        // Each record was checked with its file.
        table: EarthOrientationTable::try_new(records).unwrap_or_default(),
        paths: read,
        failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that cannot be opened ends the list; the records before it stay.
    #[test]
    fn a_file_that_cannot_be_opened_ends_the_list() {
        let part = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/tides/eop2026_1.erp"
        );
        let next = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/tides/eop2026_2.erp"
        );
        let missing = "no-such-folder/a.erp";
        let names = [part, missing, next].map(str::to_owned).to_vec();
        let got = read_files(names);
        assert_eq!(got.paths, [part]);
        assert_eq!(got.table.records().len(), 2);
        let (name, reason) = got.failed.expect("a failed file");
        assert_eq!(name, missing);
        assert!(!reason.is_empty());
    }
}
