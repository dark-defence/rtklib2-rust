// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! File name patterns with `*`.

use std::error::Error;
use std::fmt;

/// A matched file name that is not UTF-8, as lossy path text.
#[derive(Debug)]
#[non_exhaustive]
pub struct ExpandError(pub String);

impl fmt::Display for ExpandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "file name is not UTF-8 text: {}", self.0)
    }
}

impl Error for ExpandError {}

/// The files that the pattern `path` names, as RTKLIB-EX lists them on Linux and macOS,
/// on every system. `*` in the file name part stands for any text; the folder part is
/// taken as it is, up to the last `/` or `\`. ASCII case is folded for matching; names
/// with a leading dot and entries that are not regular files are skipped. Results keep
/// their path text, sorted by bytes, with no count limit (KD-CB4, module documentation
/// of `convbin/mod.rs` of `rtklib2-cli`). A folder that cannot be read gives an empty
/// list, and so does a pattern that matches nothing. A path with no `*` is a pattern
/// too: it gives the files of this name, in any case of the letters.
///
/// # Errors
///
/// [`ExpandError`] for a matched name that is not UTF-8.
///
/// ```
/// use rtklib2_stream::patterns::expand;
///
/// assert!(expand("no-such-folder/*.obs")?.is_empty());
/// # Ok::<(), rtklib2_stream::patterns::ExpandError>(())
/// ```
pub fn expand(path: &str) -> Result<Vec<String>, ExpandError> {
    let split = path.rfind('/').or_else(|| path.rfind('\\'));
    let (folder, pattern) = split.map_or(("", path), |at| path.split_at(at + 1));
    let Ok(entries) = std::fs::read_dir(if folder.is_empty() { "." } else { folder }) else {
        return Ok(Vec::new());
    };
    // RTKLIB-EX adds anchors before splitting at `*`, so the first and last tokens
    // also match the start and end of the name.
    let pattern = format!("^{}$", pattern.to_ascii_lowercase());
    let tokens: Vec<_> = pattern
        .split('*')
        .filter(|token| !token.is_empty())
        .collect();
    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text.starts_with('.') {
            continue;
        }
        let folded = format!("^{}$", text.to_ascii_lowercase());
        let mut rest = folded.as_str();
        let matches = tokens.iter().all(|token| match rest.find(token) {
            Some(at) => {
                rest = &rest[at + token.len()..];
                true
            }
            None => false,
        });
        if !matches || !std::fs::metadata(entry.path()).is_ok_and(|info| info.is_file()) {
            continue;
        }
        paths.push(path_text(folder, &name)?);
    }
    paths.sort();
    Ok(paths)
}

/// Keeps UTF-8 name text; an unrepresentable name gives a lossy error path.
fn path_text(folder: &str, name: &std::ffi::OsStr) -> Result<String, ExpandError> {
    match name.to_str() {
        Some(name) => Ok(format!("{folder}{name}")),
        None => Err(ExpandError(format!("{folder}{}", name.to_string_lossy()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Invalid byte or surrogate stays an error without a filesystem accepting it.
    #[cfg(any(unix, windows))]
    #[test]
    fn matched_name_must_be_utf8() {
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(b"x\xff".to_vec())
        };
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[u16::from(b'x'), 0xd800])
        };
        let error = path_text("logs/", &name).unwrap_err();
        assert_eq!(error.0, "logs/x\u{fffd}");
    }
}
