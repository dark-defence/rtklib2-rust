// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! File lists and output names of `convbin`.

#[cfg(test)]
#[path = "../../tests/shared/temp_dir.rs"]
mod temp_dir;

/// A matched file name that is not UTF-8, as lossy path text.
#[derive(Debug)]
pub(super) struct ExpandError(pub(super) String);

/// File list of C `expath` (`src/rtkcmn.c` lines 3374-3401), on every system.
/// ASCII case is folded for matching; names with a leading dot and entries that are
/// not regular files are skipped. Results keep their path text, sorted by bytes,
/// with no count limit (KD-CB4 of `super`).
pub(super) fn expand(path: &str) -> Result<Vec<String>, ExpandError> {
    let split = path.rfind('/').or_else(|| path.rfind('\\'));
    let (folder, pattern) = split.map_or(("", path), |at| path.split_at(at + 1));
    let Ok(entries) = std::fs::read_dir(if folder.is_empty() { "." } else { folder }) else {
        return Ok(Vec::new());
    };
    // C adds anchors before splitting at `*`, so the first and last tokens also
    // match the start and end of the name (lines 3380-3388).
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

    /// Expected names by hand from C `expath`, lines 3374-3401; regular files only.
    #[test]
    fn expand_matches_as_c() {
        let dir = temp_dir::TempDir::new("expand");
        let folder = dir.file("");
        for name in ["A.ubx", "b.UBX", "C2.ubx", ".c.ubx", "d.txt"] {
            std::fs::write(folder.join(name), []).unwrap();
        }
        std::fs::create_dir(folder.join("e.ubx")).unwrap();
        let prefix = format!(
            "{}{mark}",
            folder.display(),
            mark = std::path::MAIN_SEPARATOR
        );
        for (pattern, names) in [
            ("*.ubx", vec!["A.ubx", "C2.ubx", "b.UBX"]),
            ("a*", vec!["A.ubx"]),
            ("B.ubx", vec!["b.UBX"]),
            ("*2*", vec!["C2.ubx"]),
            ("x", vec![]),
        ] {
            let expected: Vec<_> = names.iter().map(|name| format!("{prefix}{name}")).collect();
            assert_eq!(expand(&format!("{prefix}{pattern}")).unwrap(), expected);
        }
        assert!(
            expand(&format!("{prefix}missing/*.ubx"))
                .unwrap()
                .is_empty()
        );
        // One above C `MAXEXFILE` (1024, `src/rtklib.h` line 275): no cap here.
        const FILE_COUNT: usize = 1025;
        for index in 0..FILE_COUNT {
            std::fs::write(folder.join(format!("{index:04}.part")), []).unwrap();
        }
        let all = expand(&format!("{prefix}*.part")).unwrap();
        assert_eq!(all.len(), FILE_COUNT);
        assert_eq!(all.first().unwrap(), &format!("{prefix}0000.part"));
        assert_eq!(all.last().unwrap(), &format!("{prefix}1024.part"));
    }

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
