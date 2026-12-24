// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! A file as a byte stream.
//!
//! The file stream of RTKLIB-EX. A path of a stream has the keywords of the time
//! of its open. An output file made from a parsed path has the file options
//! of its output side: the time tag file (`::T`, `::P=`), the removal of an old tag
//! file and the swap of the file (`::S`) with its margin; that code is in the module
//! `file_write`. An input file with `::T` is a replay by its time tag file, with `::+`,
//! `::x` and `::P=`; that code is in the module `file_replay`. Known differences from
//! RTKLIB-EX: KD-S4 and KD-S9 to KD-S14 in the [module documentation of
//! `stream`](crate::stream).

use std::ffi::OsString;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use rtklib2_core::time::Time;
use rtklib2_formats::keywords::{KeywordValues, replace_keywords};

use crate::Error;
use crate::file_replay::Replay;
use crate::file_write::OutputFile;
use crate::path::{Direction, FilePath};
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, Failure, StreamOptions, StreamState};

/// Message at the end of a file (RTKLIB-EX sets `end`; KD-S4).
pub(crate) const END_TEXT: &str = "end of file";

/// A file, open for reading or for writing.
///
/// At its end a read gives `Ok(0)`, the state stays `Connected` (`Active` within 200
/// ms of data) and the message is `end of file`. After the end no byte is read, also
/// when the file grows (KD-S4). A replay (`::T`) gives the bytes of its file at the
/// pace of its time tag file, gives `Ok(0)` while no record is due, and after the end
/// of its time tag file reads the bytes that are added to the file (KD-S14). A failed
/// read or write gives `Err`, the state `Error` and the error text as message (KD-S9).
/// `write` gives the bytes to the operating system at once: no buffer of the program
/// holds them.
#[derive(Debug)]
pub struct FileStream {
    handle: Handle,
    direction: Direction,
    activity: Activity,
    failure: Failure,
    at_end: bool,
}

/// The open file of a stream.
#[derive(Debug)]
enum Handle {
    /// A file with no file option.
    Plain(File),
    /// An output file with path keywords and file options.
    Output(OutputFile),
    /// An input file that is replayed by its time tag file.
    Replay(Replay),
}

/// The name of a file at its open: `path` with the time keywords of `keyword_time`.
/// `%r` and `%b` stay as they are (empty rover and base). RTKLIB-EX takes no time whose
/// whole seconds are 0: then the name is the text of `path`, also with time keywords
/// (and it does not test the result).
pub(crate) fn open_name(path: &str, keyword_time: Time) -> String {
    let mut values = KeywordValues::default();
    values.time = (keyword_time.secs() != 0).then_some(keyword_time);
    // With no time only a time keyword gives an error; RTKLIB-EX then keeps the text.
    replace_keywords(path, &values).unwrap_or_else(|_| path.to_owned())
}

/// Makes the folder of `path` when it is missing, then makes the file or empties an old
/// one (as RTKLIB-EX does).
pub(crate) fn create_with_folder(path: &str) -> io::Result<File> {
    if let Some(folder) = Path::new(path).parent() {
        // The parent of a bare file name is empty: nothing to make.
        if !folder.as_os_str().is_empty() {
            std::fs::create_dir_all(folder)?;
        }
    }
    File::create(path)
}

/// The name of the time tag file of a file: its open name and `.tag`.
pub(crate) fn tag_name(name: &str) -> String {
    format!("{name}.tag")
}

impl FileStream {
    /// Opens `path`. [`Direction::Input`] opens it read only. [`Direction::Output`]
    /// makes the folder of the file when it is missing, then makes the file or empties
    /// an old one.
    ///
    /// Path keywords are not replaced and no `.tag` file is touched. RTKLIB-EX removes
    /// an old `<path>.tag` of every output without `::T`; the open of
    /// [`open_stream`](crate::stream::open_stream) does that too.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with `path` when the folder cannot be made or the file cannot
    /// be opened (the text `file open error: <path>` of RTKLIB-EX).
    pub fn open(path: &str, direction: Direction) -> Result<FileStream, Error> {
        let open_error = |error| Error::Open {
            path: path.to_owned(),
            error,
        };
        let file = match direction {
            Direction::Input => File::open(path).map_err(open_error)?,
            Direction::Output => create_with_folder(path).map_err(open_error)?,
        };
        Ok(FileStream::new(Handle::Plain(file), direction))
    }

    /// Opens the file of a parsed path with its file options. The name has the
    /// keywords of `keyword_time` (GPS time). An output gets its time tag file and
    /// removes an old one (see `OutputFile::open`), and with `::S` it swaps its file
    /// with the margin `options.swap_margin`; its tick and time come from
    /// `options.clock`.
    ///
    /// An input with `::T` is a replay: it takes its tick from `options.clock`, opens
    /// the file and its time tag file `<name>.tag`, reads the header and sets the clock
    /// to its start time.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with the file name when the folder or the file cannot be made or
    /// opened, and with the name of the tag file when that cannot be made or written,
    /// or, for a replay, cannot be opened or has a short or bad header (KD-S11 of
    /// [`stream`](crate::stream)).
    pub(crate) fn open_with(
        file: &FilePath,
        direction: Direction,
        options: &StreamOptions,
        keyword_time: Time,
    ) -> Result<FileStream, Error> {
        let handle = match direction {
            Direction::Input => {
                let name = open_name(&file.path, keyword_time);
                if file.time_tag {
                    Handle::Replay(Replay::open(&name, file, &options.clock)?)
                } else {
                    let input =
                        File::open(&name).map_err(|error| Error::Open { path: name, error })?;
                    Handle::Plain(input)
                }
            }
            Direction::Output => Handle::Output(OutputFile::open(
                file,
                &options.clock,
                options.swap_margin,
                keyword_time,
            )?),
        };
        Ok(FileStream::new(handle, direction))
    }

    fn new(handle: Handle, direction: Direction) -> FileStream {
        FileStream {
            handle,
            direction,
            activity: Activity::default(),
            failure: Failure::default(),
            at_end: false,
        }
    }
}

/// Which file a path names, for the file check of the stream server (KD-SV1 of
/// [`crate::server`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileId {
    /// A regular file that exists.
    Existing(FileKey),
    /// A file that does not exist yet: the nearest folder above it that exists, and
    /// the names below that folder, with `.` and `..` applied.
    New {
        folder: FileKey,
        names: Vec<OsString>,
    },
}

/// A file or folder that exists: device and inode number.
#[cfg(unix)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileKey {
    device: u64,
    inode: u64,
}

/// A file or folder that exists: its canonical path (`std::fs::canonicalize`).
#[cfg(not(unix))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileKey {
    path: PathBuf,
}

#[cfg(unix)]
fn file_key(_path: &Path, metadata: &Metadata) -> Option<FileKey> {
    use std::os::unix::fs::MetadataExt;
    Some(FileKey {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

#[cfg(not(unix))]
fn file_key(path: &Path, _metadata: &Metadata) -> Option<FileKey> {
    std::fs::canonicalize(path)
        .ok()
        .map(|path| FileKey { path })
}

/// Most symbolic links with a missing target that [`file_id`] follows by their text in
/// one path; the system follows the other links. It is above the most links that Linux
/// (40, `MAXSYMLINKS` of `include/linux/namei.h`) and macOS (32, `MAXSYMLINKS` of
/// `sys/param.h`) follow in one path: the open of a path with more links fails.
const MAX_LINKS: usize = 64;

/// The file that `path` names, with no change on disk. `None` for a path that names no
/// regular file (a folder, a device, a pipe), for a path below a regular file, and for
/// a path that the system cannot look up (an error other than not found): the open
/// decides then. On systems other than Unix also `None` when the system cannot give
/// the canonical path of the file or of its folder. A symbolic link whose target does
/// not exist yet is followed by its text, as the open follows it.
/// Missing suffix names keep raw text: filesystem case and Unicode aliases are not
/// proved until entries exist (KD-SV1 of [`crate::server`]).
pub(crate) fn file_id(path: &str) -> Option<FileId> {
    resolve_path(path).ok()?.id
}

/// Whether the two paths name one regular file, with symbolic links followed. Nothing
/// on disk changes. A program that puts a file in place by a rename asks this about its
/// input first.
///
/// Two names with no file yet match when the folder that exists on their way is the
/// same one and the names below it are equal as text: names there that differ in case
/// only do not match, also on a file system that ignores case. A symbolic link to a
/// file that does not exist yet counts as the name of that file. A name with a file and
/// one without do not match.
///
/// On Unix the file is compared by device and inode, so a hard link counts; on other
/// systems by the canonical path, so a hard link does not. `false` for a folder or a
/// device and when the system cannot look a path up (KD-SV1 of [`crate::server`]).
///
/// ```
/// assert!(rtklib2_stream::file::names_one_file("new.obs", "./new.obs"));
/// assert!(!rtklib2_stream::file::names_one_file("new.obs", "new.nav"));
/// ```
pub fn names_one_file(first: &str, second: &str) -> bool {
    same_id(file_id(first).as_ref(), file_id(second).as_ref())
}

/// Shared identity and target text. `None` means a known non-regular target;
/// lookup failures stay errors. Target keeps missing `..` and dangling-link paths,
/// because the open still needs each parent on the way.
#[derive(Debug)]
struct ResolvedPath {
    target: PathBuf,
    id: Option<FileId>,
    stamp: Option<FileStamp>,
}

/// Supplementary change evidence, never a file-equivalence key.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    length: u64,
    created: Option<std::time::SystemTime>,
    modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    fn of(metadata: &Metadata) -> Self {
        Self {
            length: metadata.len(),
            created: metadata.created().ok(),
            modified: metadata.modified().ok(),
        }
    }
}

fn required_key(path: &Path, metadata: &Metadata) -> io::Result<FileKey> {
    file_key(path, metadata).ok_or_else(|| io::Error::other("file identity unavailable"))
}

fn resolve_path(path: &str) -> io::Result<ResolvedPath> {
    let mut path = std::path::absolute(path)?;
    let mut links = 0;
    // `head` is the longest leading part that exists, `names` the rest from the first
    // part that is not found, with `.` dropped and `..` taken off the last name. With
    // no name left, `..` goes onto `head`: the system then resolves it from the real
    // folder, as the open does.
    let (head, names) = 'path: loop {
        let mut head = PathBuf::new();
        let mut names: Vec<OsString> = Vec::new();
        for (index, component) in path.components().enumerate() {
            match component {
                Component::Prefix(_) | Component::RootDir => head.push(component),
                Component::CurDir => {}
                Component::ParentDir if names.pop().is_some() => {}
                _ if !names.is_empty() => names.push(component.as_os_str().to_owned()),
                _ => {
                    let next = head.join(component);
                    match std::fs::metadata(&next) {
                        Ok(_) => head = next,
                        Err(error) if error.kind() == ErrorKind::NotADirectory => {
                            return Ok(ResolvedPath {
                                target: path,
                                id: None,
                                stamp: None,
                            });
                        }
                        Err(error) if error.kind() == ErrorKind::NotFound => {
                            match std::fs::symlink_metadata(&next) {
                                Err(error) if error.kind() == ErrorKind::NotFound => {
                                    names.push(component.as_os_str().to_owned());
                                    continue;
                                }
                                Ok(metadata) if metadata.file_type().is_symlink() => {}
                                Ok(_) => return Err(io::Error::other("file identity changed")),
                                Err(error) => return Err(error),
                            }
                            let target = std::fs::read_link(&next)?;
                            // Missing link target: an earlier open may make a parent.
                            // Follow target text with the remaining path.
                            links += 1;
                            if links > MAX_LINKS {
                                return Err(io::Error::other("too many symbolic links"));
                            }
                            let rest: PathBuf = path.components().skip(index + 1).collect();
                            path = head.join(target);
                            if !rest.as_os_str().is_empty() {
                                path.push(rest);
                            }
                            continue 'path;
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        break (head, names);
    };
    let metadata = std::fs::metadata(&head)?;
    let id = if names.is_empty() {
        if metadata.is_file() {
            Some(FileId::Existing(required_key(&head, &metadata)?))
        } else {
            None
        }
    } else if metadata.is_dir() {
        Some(FileId::New {
            folder: required_key(&head, &metadata)?,
            names,
        })
    } else {
        None
    };
    let stamp = matches!(id, Some(FileId::Existing(_))).then(|| FileStamp::of(&metadata));
    Ok(ResolvedPath {
        target: path,
        id,
        stamp,
    })
}

/// Why ordered output preparation failed. Slot indexes start at zero.
#[non_exhaustive]
#[derive(Debug)]
pub enum OutputFailure {
    /// An output names an input file.
    InputAlias {
        /// Input slot.
        input: usize,
        /// Output slot.
        output: usize,
    },
    /// Two outputs name one file.
    OutputAlias {
        /// Earlier output slot.
        first: usize,
        /// Later output slot.
        second: usize,
    },
    /// Ordinary parent creation or output open failure.
    Open {
        /// Output slot.
        output: usize,
        /// Operating system error.
        error: io::Error,
    },
    /// Identity could not be established or changed during preparation.
    Identity {
        /// Path whose identity is uncertain.
        path: PathBuf,
        /// Lookup error or changed-identity explanation.
        error: io::Error,
    },
}

/// Preparation failure and paths that could not be safely cleaned up.
#[non_exhaustive]
#[derive(Debug)]
pub struct OutputError {
    /// Primary failure, retained even when cleanup fails.
    pub failure: OutputFailure,
    /// Remaining owned paths or paths whose ownership changed. No recursive removal.
    pub cleanup: Vec<PathBuf>,
}

impl std::fmt::Display for OutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.failure {
            OutputFailure::InputAlias { input, output } => {
                write!(f, "output {output} names input {input}")?;
            }
            OutputFailure::OutputAlias { first, second } => {
                write!(f, "outputs {first} and {second} name one file")?;
            }
            OutputFailure::Open { output, error } => {
                write!(f, "output {output} open error: {error}")?;
            }
            OutputFailure::Identity { path, error } => {
                write!(f, "file identity error: {}: {error}", path.display())?;
            }
        }
        for path in &self.cleanup {
            write!(f, "; cleanup failed: {}", path.display())?;
        }
        Ok(())
    }
}

impl std::error::Error for OutputError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.failure {
            OutputFailure::Open { error, .. } | OutputFailure::Identity { error, .. } => {
                Some(error)
            }
            _ => None,
        }
    }
}

/// Opens distinct ordered outputs without truncating existing files before identity
/// checks pass. Empty output text disables its slot. Inputs are never opened here.
///
/// Missing files are reserved exclusively in their actual parent namespace, so case,
/// Unicode and creation-time aliases follow the filesystem. Missing original-path
/// parents are made in slot order. Dangling links are followed; their target parents
/// are not made unless an original output path needs them. Reserved handles are
/// returned without reopening; no data is written by this function.
///
/// On collision or uncertain identity, closes handles and removes only its own new
/// files and empty folders, in reverse creation order. Ordinary open failures keep
/// earlier new files empty; later reservations are removed. Existing files are
/// unchanged until all identities pass, then opened/truncated in slot order. A
/// crash or failed cleanup can leave empty reservations and folders.
///
/// Existing identity uses device/inode on Unix, canonical paths elsewhere. Existing
/// Windows hard links, cross-filesystem views and external namespace races remain
/// limits; see KD-SV1 of [`crate::server`]. Known non-regular paths retain ordinary
/// open behavior. No stream server policy is changed by this operation.
///
/// # Errors
///
/// [`OutputError`] gives the primary clash, open or identity failure and every failed
/// cleanup path. Changed ownership is left untouched and reported as failed cleanup.
///
/// ```
/// use std::io::Write;
/// use std::path::Path;
/// use rtklib2_stream::file::create_distinct_outputs;
///
/// fn write_output(folder: &Path) -> Result<(), Box<dyn std::error::Error>> {
///     let path = folder.join("out.bin");
///     let names = [path.to_str().ok_or("path is not UTF-8")?, ""];
///     let mut files = create_distinct_outputs(&[], &names)?;
///     if let Some(file) = &mut files[0] {
///         file.write_all(b"data")?;
///     }
///     Ok(())
/// }
/// ```
pub fn create_distinct_outputs(
    inputs: &[&str],
    outputs: &[&str],
) -> Result<Vec<Option<File>>, OutputError> {
    prepare_outputs(inputs, outputs, false)
}

/// As [`create_distinct_outputs`], for outputs that are made together or not at all:
/// old files are cut only after every output is open, and an open failure removes all
/// new files and folders.
pub(crate) fn create_distinct_outputs_together(
    inputs: &[&str],
    outputs: &[&str],
) -> Result<Vec<Option<File>>, OutputError> {
    prepare_outputs(inputs, outputs, true)
}

fn prepare_outputs(
    inputs: &[&str],
    outputs: &[&str],
    together: bool,
) -> Result<Vec<Option<File>>, OutputError> {
    let mut preparation = Preparation::new(inputs, outputs).map_err(|failure| OutputError {
        failure,
        cleanup: Vec::new(),
    })?;
    preparation.together = together;
    let result = preparation
        .reserve()
        .and_then(|()| preparation.open_existing());
    match result {
        Ok(()) => Ok(preparation.files),
        Err(failure) => Err(preparation.fail(failure, remove_owned)),
    }
}

/// Cuts a regular file to no bytes; a device or a pipe has no length to cut.
fn cut(file: &File) -> io::Result<()> {
    if file.metadata()?.is_file() {
        file.set_len(0)?;
    }
    Ok(())
}

/// One exclusively created object; an unavailable key permits no cleanup deletion.
struct OwnedPath {
    path: PathBuf,
    key: Option<FileKey>,
    stamp: Option<FileStamp>,
    directory: bool,
    slot: usize,
}

fn remove_owned(owned: &OwnedPath) -> io::Result<()> {
    let metadata = match std::fs::symlink_metadata(&owned.path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let right_type = if owned.directory {
        metadata.is_dir()
    } else {
        metadata.is_file()
    };
    // Own child creation changes directory size and modified time. Only available
    // creation time supplements the directory key; regular files stay unwritten.
    let same_stamp = owned.stamp.as_ref().is_some_and(|stamp| {
        if owned.directory {
            stamp.created.is_none() || stamp.created == metadata.created().ok()
        } else {
            stamp == &FileStamp::of(&metadata)
        }
    });
    if !right_type
        || !same_stamp
        || owned.key.is_none()
        || file_key(&owned.path, &metadata) != owned.key
    {
        return Err(io::Error::other("cleanup ownership changed"));
    }
    if owned.directory {
        std::fs::remove_dir(&owned.path)
    } else {
        std::fs::remove_file(&owned.path)
    }
}

fn identity_error(path: &str, error: io::Error) -> OutputFailure {
    OutputFailure::Identity {
        path: PathBuf::from(path),
        error,
    }
}

fn resolve_checked(path: &str) -> Result<ResolvedPath, OutputFailure> {
    resolve_path(path).map_err(|error| identity_error(path, error))
}

fn same_id(first: Option<&FileId>, second: Option<&FileId>) -> bool {
    first.is_some() && first == second
}

struct Preparation<'a> {
    inputs: &'a [&'a str],
    outputs: &'a [&'a str],
    initial_inputs: Vec<ResolvedPath>,
    initial_outputs: Vec<Option<ResolvedPath>>,
    files: Vec<Option<File>>,
    owned: Vec<OwnedPath>,
    together: bool,
}

impl<'a> Preparation<'a> {
    fn new(inputs: &'a [&'a str], outputs: &'a [&'a str]) -> Result<Self, OutputFailure> {
        let initial_inputs = inputs
            .iter()
            .map(|name| resolve_checked(name))
            .collect::<Result<_, _>>()?;
        let initial_outputs = Self::resolve_outputs(outputs)?;
        let preparation = Self {
            inputs,
            outputs,
            initial_inputs,
            initial_outputs,
            files: outputs.iter().map(|_| None).collect(),
            owned: Vec::new(),
            together: false,
        };
        preparation.check()?;
        Ok(preparation)
    }

    fn resolve_outputs(names: &[&str]) -> Result<Vec<Option<ResolvedPath>>, OutputFailure> {
        names
            .iter()
            .map(|name| {
                if name.is_empty() {
                    Ok(None)
                } else {
                    resolve_checked(name).map(Some)
                }
            })
            .collect()
    }

    fn check(&self) -> Result<Vec<Option<ResolvedPath>>, OutputFailure> {
        let inputs = self
            .inputs
            .iter()
            .map(|name| resolve_checked(name))
            .collect::<Result<Vec<_>, _>>()?;
        let outputs = Self::resolve_outputs(self.outputs)?;
        for (second, resolved) in outputs.iter().enumerate() {
            let Some(resolved) = resolved else { continue };
            for (input, earlier) in inputs.iter().enumerate() {
                if same_id(earlier.id.as_ref(), resolved.id.as_ref()) {
                    return Err(OutputFailure::InputAlias {
                        input,
                        output: second,
                    });
                }
            }
            for (first, earlier) in outputs[..second].iter().enumerate() {
                if let Some(earlier) = earlier
                    && same_id(earlier.id.as_ref(), resolved.id.as_ref())
                {
                    return Err(OutputFailure::OutputAlias { first, second });
                }
            }
        }
        for ((name, initial), current) in self.inputs.iter().zip(&self.initial_inputs).zip(&inputs)
        {
            if initial.id != current.id || initial.stamp != current.stamp {
                return Err(identity_error(
                    name,
                    io::Error::other("input identity changed"),
                ));
            }
        }
        for (index, current) in outputs.iter().enumerate() {
            let (Some(initial), Some(current)) = (&self.initial_outputs[index], current) else {
                continue;
            };
            let reserved = self
                .owned
                .iter()
                .find(|owned| !owned.directory && owned.slot == index);
            let changed = match reserved {
                Some(owned) => {
                    let expected = owned.key.clone().map(FileId::Existing);
                    expected.is_none()
                        || current.id != expected
                        || owned.stamp.is_none()
                        || current.stamp != owned.stamp
                }
                None => match &initial.id {
                    Some(FileId::New { .. }) => matches!(current.id, Some(FileId::Existing(_))),
                    _ => initial.id != current.id || initial.stamp != current.stamp,
                },
            };
            if changed {
                return Err(identity_error(
                    self.outputs[index],
                    io::Error::other("output identity changed"),
                ));
            }
        }
        Ok(outputs)
    }

    fn make_parent(&mut self, folder: &Path, slot: usize) -> Result<(), OutputFailure> {
        if folder.as_os_str().is_empty() || folder.is_dir() {
            return Ok(());
        }
        let mut result = std::fs::create_dir(folder);
        if result
            .as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::NotFound)
            && let Some(parent) = folder.parent()
        {
            self.make_parent(parent, slot)?;
            result = std::fs::create_dir(folder);
        }
        match result {
            Ok(()) => {
                let metadata = std::fs::metadata(folder).ok();
                let key = metadata.as_ref().and_then(|info| file_key(folder, info));
                let known = key.is_some();
                self.owned.push(OwnedPath {
                    path: folder.to_owned(),
                    key,
                    stamp: metadata.as_ref().map(FileStamp::of),
                    directory: true,
                    slot,
                });
                if !known {
                    return Err(OutputFailure::Identity {
                        path: folder.to_owned(),
                        error: io::Error::other("folder identity unavailable"),
                    });
                }
                self.check()?;
                Ok(())
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists && folder.is_dir() => Ok(()),
            Err(error) => {
                self.check()?;
                Err(OutputFailure::Open {
                    output: slot,
                    error,
                })
            }
        }
    }

    fn reserve(&mut self) -> Result<(), OutputFailure> {
        for (index, name) in self.outputs.iter().enumerate() {
            if name.is_empty() {
                continue;
            }
            if let Some(folder) = Path::new(name).parent() {
                self.make_parent(folder, index)?;
            }
            let resolved = self.check()?;
            let Some(resolved) = &resolved[index] else {
                continue;
            };
            if matches!(resolved.id, Some(FileId::New { .. })) {
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&resolved.target)
                {
                    Ok(file) => {
                        let metadata = file.metadata().ok();
                        let key = metadata
                            .as_ref()
                            .and_then(|info| file_key(&resolved.target, info));
                        self.owned.push(OwnedPath {
                            path: resolved.target.clone(),
                            key,
                            stamp: metadata.as_ref().map(FileStamp::of),
                            directory: false,
                            slot: index,
                        });
                        self.files[index] = Some(file);
                        self.check()?;
                    }
                    Err(error) => {
                        self.check()?;
                        return Err(OutputFailure::Open {
                            output: index,
                            error,
                        });
                    }
                }
            }
        }
        self.check()?;
        Ok(())
    }

    fn open_existing(&mut self) -> Result<(), OutputFailure> {
        let failed = |output, error| OutputFailure::Open { output, error };
        let mut old = Vec::new();
        for (index, name) in self.outputs.iter().enumerate() {
            if !name.is_empty() && self.files[index].is_none() {
                let file = OpenOptions::new()
                    .write(true)
                    .truncate(!self.together)
                    .open(name)
                    .map_err(|error| failed(index, error))?;
                self.files[index] = Some(file);
                old.push(index);
            }
        }
        if self.together {
            for index in old {
                if let Some(file) = &self.files[index] {
                    cut(file).map_err(|error| failed(index, error))?;
                }
            }
        }
        Ok(())
    }

    fn fail(
        mut self,
        failure: OutputFailure,
        mut remove: impl FnMut(&OwnedPath) -> io::Result<()>,
    ) -> OutputError {
        self.files.clear();
        let keep_through = match failure {
            OutputFailure::Open { output, .. } if !self.together => Some(output),
            _ => None,
        };
        let mut cleanup = Vec::new();
        for owned in self.owned.iter().rev() {
            if keep_through.is_none_or(|slot| owned.slot > slot) && remove(owned).is_err() {
                cleanup.push(owned.path.clone());
            }
        }
        OutputError { failure, cleanup }
    }
}

impl ByteStream for FileStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.direction != Direction::Input {
            return Ok(0);
        }
        self.failure.check()?;
        if self.at_end {
            return Ok(0);
        }
        let result = match &mut self.handle {
            Handle::Plain(file) => map_read_result(buffer.len(), file.read(buffer), END_TEXT),
            Handle::Replay(replay) => {
                // A replay never sets `at_end`: its end is not final (KD-S14).
                return match replay.read(buffer) {
                    Ok(count) => {
                        self.activity.moved(count);
                        Ok(count)
                    }
                    Err(error) => Err(self.failure.keep(Error::Io(error))),
                };
            }
            Handle::Output(_) => return Ok(0),
        };
        match result {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            // The end of a file is no failure (RTKLIB-EX gives 0); it is final
            // (KD-S4).
            Err(Error::Io(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                self.at_end = true;
                Ok(0)
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if self.direction != Direction::Output {
            return Ok(0);
        }
        self.failure.check()?;
        let written = match &mut self.handle {
            Handle::Plain(file) => file
                .write_all(bytes)
                .map(|()| bytes.len())
                .map_err(Error::Io),
            // An input is checked above.
            Handle::Replay(_) => return Ok(0),
            Handle::Output(output) => output.write(bytes),
        };
        match written {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        if let Some(text) = self.failure.text() {
            return Some(text.to_owned());
        }
        match &self.handle {
            Handle::Replay(replay) => replay.message().map(str::to_owned),
            _ => self.at_end.then(|| END_TEXT.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::stream::test_support::{Temp, assert_active_since};

    // RTKLIB-EX takes no time whose whole seconds are 0 and keeps the text of the path
    // (source, read); one second later the keywords take 1970.
    #[test]
    fn open_name_keeps_the_text_at_time_zero() {
        let zero = Time::from_parts(0, 0.5).unwrap();
        assert_eq!(open_name("a_%Y.ubx", zero), "a_%Y.ubx");
        assert_eq!(open_name("a_%r.ubx", zero), "a_%r.ubx");
        let one = Time::from_parts(1, 0.0).unwrap();
        assert_eq!(open_name("a_%Y.ubx", one), "a_1970.ubx");
    }

    /// Made-up bytes with no repeat of a short period.
    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    fn read_all(stream: &mut FileStream, chunk: usize) -> Vec<u8> {
        let mut received = Vec::new();
        let mut buffer = vec![0u8; chunk];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            if count == 0 {
                return received;
            }
            received.extend_from_slice(&buffer[..count]);
        }
    }

    // All bytes in order for buffers of 1, 7 and 4096 bytes; `Ok(0)` and `Connected`
    // at the end. The message `end of file` is known difference KD-S4 of the module
    // documentation of `crate::stream`: rule of rtklib2. The bytes and the state are
    // those of RTKLIB-EX.
    #[test]
    fn file_read_in_order() {
        let data = sample(10_000);
        let temp = Temp::new("read.bin");
        std::fs::write(&temp.0, &data).unwrap();
        for chunk in [1, 7, 4096] {
            let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
            assert_eq!(read_all(&mut stream, chunk), data, "chunk {chunk}");
            let mut buffer = vec![0u8; chunk];
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
            assert_eq!(stream.message().as_deref(), Some("end of file"));
            // Still open at the end; `Active` right after data (as in RTKLIB-EX).
            assert!(matches!(
                stream.state(),
                StreamState::Connected | StreamState::Active
            ));
        }
    }

    // Active right after data, Connected after a pause over 200 ms (RTKLIB-EX value).
    // The sleep of 300 ms is never shorter, so `Connected` is sure.
    #[test]
    fn file_state_active_then_connected() {
        let temp = Temp::new("state.bin");
        std::fs::write(&temp.0, [1u8, 2, 3]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
        assert_eq!(stream.state(), StreamState::Connected);
        let mut buffer = [0u8; 8];
        let before = Instant::now();
        assert_eq!(stream.read(&mut buffer).unwrap(), 3);
        assert_active_since(stream.state(), before);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.state(), StreamState::Connected);
    }

    // KD-S4: the end of a file is final. Expected values: the read path of RTKLIB-EX
    // (source, read: no clearing of the end indicator, no new open) and the C standard
    // rule that a read with the end-of-file indicator set gives no byte (C11 7.21.7.1,
    // 7.21.8.1). Not checked by a run of C.
    #[test]
    fn file_end_is_final() {
        let temp = Temp::new("grow.bin");
        std::fs::write(&temp.0, [1u8, 2]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Input).unwrap();
        // RTKLIB-EX clears the message at the open and sets none.
        assert_eq!(stream.message(), None);
        let mut buffer = [0u8; 8];
        assert_eq!(stream.read(&mut buffer).unwrap(), 2);
        assert_eq!(stream.message(), None);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.message().as_deref(), Some("end of file"));
        // The file grows: no byte is read, the message stays.
        let mut appender = std::fs::OpenOptions::new()
            .append(true)
            .open(&temp.0)
            .unwrap();
        appender.write_all(&[9, 8, 7]).unwrap();
        for _ in 0..2 {
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
            assert_eq!(stream.message().as_deref(), Some("end of file"));
        }
    }

    // Output: creates, truncates, and the bytes are on disk after each `write`.
    #[test]
    fn file_write_creates_truncates_and_is_unbuffered() {
        let temp = Temp::new("write.bin");
        std::fs::write(&temp.0, vec![0xEE; 100]).unwrap();
        let mut stream = FileStream::open(temp.text(), Direction::Output).unwrap();
        // Truncated at open.
        assert_eq!(std::fs::read(&temp.0).unwrap().len(), 0);
        let data = sample(1000);
        let mut written = Vec::new();
        let before = Instant::now();
        for block in data.chunks(333) {
            assert_eq!(stream.write(block).unwrap(), block.len());
            written.extend_from_slice(block);
            // The stream is still open: no buffer of the program holds bytes.
            assert_eq!(std::fs::read(&temp.0).unwrap(), written);
        }
        assert_active_since(stream.state(), before);
        assert_eq!(stream.write(&[]).unwrap(), 0);
        // A new file is made when none exists.
        let fresh = Temp::new("fresh.bin");
        let mut stream = FileStream::open(fresh.text(), Direction::Output).unwrap();
        stream.write(&[5, 6]).unwrap();
        assert_eq!(std::fs::read(&fresh.0).unwrap(), [5, 6]);
    }

    // The wrong direction gives `Ok(0)`, no change of the file or the state.
    #[test]
    fn file_direction() {
        let temp = Temp::new("direction.bin");
        std::fs::write(&temp.0, [1u8, 2, 3]).unwrap();
        let mut input = FileStream::open(temp.text(), Direction::Input).unwrap();
        assert_eq!(input.write(&[9, 9]).unwrap(), 0);
        assert_eq!(input.state(), StreamState::Connected);
        assert_eq!(std::fs::read(&temp.0).unwrap(), [1, 2, 3]);
        let mut buffer = [0u8; 8];
        assert_eq!(input.read(&mut buffer).unwrap(), 3);
        drop(input);
        let mut output = FileStream::open(temp.text(), Direction::Output).unwrap();
        // The output open emptied the file; put bytes in and try to read them.
        output.write(&[4, 5, 6]).unwrap();
        assert_eq!(output.read(&mut buffer).unwrap(), 0);
        assert_eq!(std::fs::read(&temp.0).unwrap(), [4, 5, 6]);
    }

    // The missing folder is made.
    #[test]
    fn file_output_makes_the_folder() {
        let folder = Temp::new("folder");
        let path = folder.0.join("a").join("b").join("out.bin");
        let mut stream = FileStream::open(path.to_str().unwrap(), Direction::Output).unwrap();
        stream.write(&[1, 2, 3]).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3]);
    }

    // A missing input file is an error with the path (the text
    // `file open error: <path>` of RTKLIB-EX).
    #[test]
    fn file_missing_input_is_an_open_error() {
        let folder = Temp::new("missing");
        let path = folder.0.join("none.bin");
        let text = path.to_str().unwrap();
        match FileStream::open(text, Direction::Input) {
            Err(Error::Open { path, error }) => {
                assert_eq!(path, text);
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
            }
            other => panic!("unexpected {other:?}"),
        }
        // The input open made no folder.
        assert!(!folder.0.exists());
    }

    // KD-S9, Unix: a read of a folder fails (EISDIR). `Err`, `Error`, the text, and the
    // same error again.
    #[cfg(unix)]
    #[test]
    fn file_failed_read_is_kept() {
        let folder = Temp::new("folder-as-file");
        std::fs::create_dir_all(&folder.0).unwrap();
        let mut stream = FileStream::open(folder.text(), Direction::Input).unwrap();
        let mut buffer = [0u8; 8];
        let first = match stream.read(&mut buffer) {
            Err(Error::Io(error)) => error,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(stream.state(), StreamState::Error);
        assert_eq!(stream.message(), Some(first.to_string()));
        match stream.read(&mut buffer) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), first.kind());
                assert_eq!(error.to_string(), first.to_string());
            }
            other => panic!("unexpected {other:?}"),
        }
        // The wrong direction is checked first: `Ok(0)`, no change.
        assert_eq!(stream.write(&[1]).unwrap(), 0);
    }

    // KD-S9, Linux: `/dev/full` takes no byte (ENOSPC).
    #[cfg(target_os = "linux")]
    #[test]
    fn file_failed_write_is_kept() {
        let mut stream = FileStream::open("/dev/full", Direction::Output).unwrap();
        let first = match stream.write(&[1, 2, 3]) {
            Err(Error::Io(error)) => error,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(stream.state(), StreamState::Error);
        assert_eq!(stream.message(), Some(first.to_string()));
        match stream.write(&[4]) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), first.kind());
                assert_eq!(error.to_string(), first.to_string());
            }
            other => panic!("unexpected {other:?}"),
        }
        // The wrong direction is checked first.
        let mut buffer = [0u8; 4];
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
    }

    // Expected values: made-up folders, files and links, so which names open one file
    // is known by construction. RTKLIB-EX has no such check: known difference KD-SV1 of
    // the module documentation of `crate::server`, so there is no C result.
    fn id_of(path: &Path) -> Option<FileId> {
        file_id(path.to_str().expect("path text"))
    }

    fn is_existing(id: &Option<FileId>) -> bool {
        matches!(id, Some(FileId::Existing(_)))
    }

    /// File constructions and standard open/seek behavior supply these properties;
    /// RTKLIB-EX has no reservation check. Checks known difference KD-CB5 of the
    /// module documentation of `convbin/mod.rs` of `rtklib2-cli`: a new output file is
    /// made empty before any open and an existing one keeps its bytes. This is the rule
    /// of rtklib2.
    #[test]
    fn distinct_outputs_keep_slots_and_reserved_handles() {
        use std::io::{Seek, SeekFrom};
        let dir = Temp::new("prepared-handles");
        std::fs::create_dir_all(&dir.0).unwrap();
        let new = dir.0.join("new").to_str().unwrap().to_owned();
        let old = dir.0.join("old").to_str().unwrap().to_owned();
        std::fs::write(&old, b"sentinel").unwrap();
        let names = [new.as_str(), "", old.as_str()];
        let mut prepared = Preparation::new(&[], &names).unwrap();
        prepared.reserve().unwrap();
        assert!(std::fs::read(&new).unwrap().is_empty());
        assert_eq!(std::fs::read(&old).unwrap(), b"sentinel");
        assert!(prepared.files[1].is_none() && prepared.files[2].is_none());
        prepared.files[0]
            .as_mut()
            .unwrap()
            .seek(SeekFrom::Start(7))
            .unwrap();
        prepared.open_existing().unwrap();
        assert_eq!(
            prepared.files[0]
                .as_mut()
                .unwrap()
                .stream_position()
                .unwrap(),
            7
        );
        assert!(std::fs::read(&old).unwrap().is_empty());
        drop(prepared);
        let mut files = create_distinct_outputs(&[], &names).unwrap();
        assert_eq!(files.len(), 3);
        assert!(files[1].is_none());
        files[0].as_mut().unwrap().write_all(b"new").unwrap();
        files[2].as_mut().unwrap().write_all(b"old").unwrap();
        assert_eq!(std::fs::read(&new).unwrap(), b"new");
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
    }

    // Checks known difference KD-CB5 of the module documentation of `convbin/mod.rs`
    // of `rtklib2-cli`: an output that names an input is refused and a new output is
    // not made. RTKLIB-EX compares text only. This is the rule of rtklib2.
    #[test]
    fn distinct_outputs_report_slot_indexes_without_creation() {
        let dir = Temp::new("prepared-indexes");
        std::fs::create_dir_all(&dir.0).unwrap();
        let input = dir.0.join("input").to_str().unwrap().to_owned();
        let fresh = dir.0.join("fresh").to_str().unwrap().to_owned();
        std::fs::write(&input, b"input").unwrap();
        let error = create_distinct_outputs(&[&input], &[&fresh, "", &input]).unwrap_err();
        assert!(matches!(
            error.failure,
            OutputFailure::InputAlias {
                input: 0,
                output: 2
            }
        ));
        assert!(error.cleanup.is_empty() && !Path::new(&fresh).exists());
        let error = create_distinct_outputs(&[], &["", &fresh, &fresh]).unwrap_err();
        assert!(matches!(
            error.failure,
            OutputFailure::OutputAlias {
                first: 1,
                second: 2
            }
        ));
        assert!(error.cleanup.is_empty() && !Path::new(&fresh).exists());
        assert_eq!(std::fs::read(&input).unwrap(), b"input");
    }

    // Checks known difference KD-CB5 of the module documentation of `convbin/mod.rs`
    // of `rtklib2-cli`: after an open failure the earlier new outputs stay empty and
    // the later reservations are removed. This is the rule of rtklib2.
    #[test]
    fn distinct_outputs_retain_earlier_new_files_on_open_error() {
        let dir = Temp::new("prepared-open-error");
        std::fs::create_dir_all(dir.0.join("blocked")).unwrap();
        let early = dir.0.join("early").to_str().unwrap().to_owned();
        let blocked = dir.0.join("blocked").to_str().unwrap().to_owned();
        let late = dir.0.join("later/file").to_str().unwrap().to_owned();
        let error = create_distinct_outputs(&[], &[&early, &blocked, &late]).unwrap_err();
        assert!(matches!(
            error.failure,
            OutputFailure::Open { output: 1, .. }
        ));
        assert!(error.cleanup.is_empty());
        assert!(std::fs::read(&early).unwrap().is_empty());
        assert!(!dir.0.join("later").exists());
        std::fs::write(&early, b"sentinel").unwrap();
        let invalid = dir.0.join("early/child").to_str().unwrap().to_owned();
        let error = create_distinct_outputs(&[], &[&early, &invalid]).unwrap_err();
        assert!(matches!(
            error.failure,
            OutputFailure::Open { output: 1, .. }
        ));
        assert_eq!(std::fs::read(&early).unwrap(), b"sentinel");
    }

    /// A deterministic remove failure retains primary failure and both residue paths.
    #[test]
    fn reservation_cleanup_reports_failed_removal() {
        let dir = Temp::new("prepared-cleanup-failure");
        std::fs::create_dir_all(&dir.0).unwrap();
        let file = dir.0.join("new/file").to_str().unwrap().to_owned();
        let names = [file.as_str()];
        let mut prepared = Preparation::new(&[], &names).unwrap();
        prepared.reserve().unwrap();
        std::fs::write(dir.0.join("new/foreign"), b"keep").unwrap();
        let failure = OutputFailure::OutputAlias {
            first: 0,
            second: 1,
        };
        let error = prepared.fail(failure, |owned| {
            if owned.directory {
                remove_owned(owned)
            } else {
                Err(io::Error::other("remove failed"))
            }
        });
        assert!(matches!(
            error.failure,
            OutputFailure::OutputAlias {
                first: 0,
                second: 1
            }
        ));
        assert_eq!(error.cleanup, [PathBuf::from(&file), dir.0.join("new")]);
        assert!(error.to_string().contains("cleanup failed:"));
        assert!(std::fs::read(&file).unwrap().is_empty());
        assert_eq!(std::fs::read(dir.0.join("new/foreign")).unwrap(), b"keep");
    }

    #[test]
    fn reservation_cleanup_leaves_replaced_ownership_untouched() {
        let dir = Temp::new("prepared-cleanup-replaced");
        std::fs::create_dir_all(&dir.0).unwrap();
        let file = dir.0.join("new").to_str().unwrap().to_owned();
        let names = [file.as_str()];
        let mut prepared = Preparation::new(&[], &names).unwrap();
        prepared.reserve().unwrap();
        std::fs::rename(&file, dir.0.join("moved")).unwrap();
        std::fs::write(&file, b"foreign").unwrap();
        let failure = prepared.check().unwrap_err();
        assert!(matches!(failure, OutputFailure::Identity { .. }));
        let error = prepared.fail(failure, remove_owned);
        assert_eq!(error.cleanup, [PathBuf::from(&file)]);
        assert_eq!(std::fs::read(&file).unwrap(), b"foreign");
        assert!(std::fs::read(dir.0.join("moved")).unwrap().is_empty());
    }

    // Checks the reservation rule of known difference KD-CB5 of the module
    // documentation of `convbin/mod.rs` of `rtklib2-cli`: no output is truncated until
    // the checks pass. RTKLIB-EX has no such check.
    #[test]
    fn existing_identity_change_stops_before_output_truncation() {
        let dir = Temp::new("prepared-existing-replaced");
        std::fs::create_dir_all(&dir.0).unwrap();
        let old = dir.0.join("old").to_str().unwrap().to_owned();
        let new = dir.0.join("new").to_str().unwrap().to_owned();
        std::fs::write(&old, b"sentinel").unwrap();
        let names = [old.as_str(), new.as_str()];
        let mut prepared = Preparation::new(&[], &names).unwrap();
        std::fs::rename(&old, dir.0.join("saved")).unwrap();
        std::fs::write(&old, b"changed").unwrap();
        let failure = prepared.reserve().unwrap_err();
        assert!(matches!(failure, OutputFailure::Identity { .. }));
        let error = prepared.fail(failure, remove_owned);
        assert!(error.cleanup.is_empty());
        assert_eq!(std::fs::read(&old).unwrap(), b"changed");
        assert_eq!(std::fs::read(dir.0.join("saved")).unwrap(), b"sentinel");
        assert!(!Path::new(&new).exists());
        let error = create_distinct_outputs(&[], &[&old, "\0"]).unwrap_err();
        assert!(matches!(error.failure, OutputFailure::Identity { .. }));
        assert_eq!(std::fs::read(&old).unwrap(), b"changed");
    }

    // Rule of known difference KD-SV1 of `rtklib2_stream::server`: two paths clash
    // when they name one file; RTKLIB-EX compares the text. Rule of rtklib2.
    #[test]
    fn same_file_compares_the_file_itself() {
        let dir = Temp::new("same-file");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("x"), b"x").unwrap();
        std::fs::write(dir.0.join("y2"), b"y").unwrap();
        let at = |name: &str| dir.0.join(name).to_str().expect("path text").to_string();
        let same_file = names_one_file;
        // An existing file by two names.
        assert!(same_file(&at("x"), &at("./x")));
        // A file that does not exist yet, by two names.
        assert!(!dir.0.join("y").exists());
        assert!(same_file(&at("sub/../y"), &at("y")));
        // Two files, a new file and an old one.
        assert!(!same_file(&at("x"), &at("y")));
        assert!(!same_file(&at("x"), &at("y2")));
        // A folder is no regular file, also with itself.
        assert!(!same_file(&at("sub"), &at("sub")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.0.join("x"), dir.0.join("link")).unwrap();
            assert!(same_file(&at("link"), &at("x")));
        }
    }

    #[test]
    fn file_id_finds_one_existing_file_by_each_name() {
        let dir = Temp::new("id-existing");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        std::fs::write(dir.0.join("b"), b"b").unwrap();
        let a = id_of(&dir.0.join("a"));
        assert!(is_existing(&a));
        for name in ["./a", "sub/../a", "missing/../a"] {
            assert_eq!(id_of(&dir.0.join(name)), a, "{name}");
        }
        let b = id_of(&dir.0.join("b"));
        assert!(is_existing(&b));
        assert_ne!(a, b);
        assert!(!dir.0.join("missing").exists());
    }

    #[test]
    fn file_id_of_a_new_file_is_its_folder_and_names() {
        let dir = Temp::new("id-new");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        let new = id_of(&dir.0.join("new"));
        assert!(matches!(new, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("./new")), new);
        assert_eq!(id_of(&dir.0.join("gone/../new")), new);
        let deep = id_of(&dir.0.join("n1/new"));
        assert!(matches!(deep, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("n1/./new")), deep);
        assert_ne!(deep, new);
        assert_ne!(deep, id_of(&dir.0.join("n2/new")));
        let entries = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(entries, 1, "nothing is made");
    }

    // Unix only: links need no rights there.
    #[cfg(unix)]
    #[test]
    fn file_id_follows_links() {
        use std::os::unix::fs::symlink;
        let dir = Temp::new("id-links");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        symlink(dir.0.join("a"), dir.0.join("l")).unwrap();
        std::fs::hard_link(dir.0.join("a"), dir.0.join("h")).unwrap();
        symlink(dir.0.join("sub"), dir.0.join("lf")).unwrap();
        let a = id_of(&dir.0.join("a"));
        assert!(is_existing(&a));
        assert_eq!(id_of(&dir.0.join("l")), a);
        assert_eq!(id_of(&dir.0.join("h")), a);
        let new = id_of(&dir.0.join("sub/new"));
        assert!(matches!(new, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("lf/new")), new);
    }

    #[test]
    fn file_id_leaves_out_what_is_no_regular_file() {
        let dir = Temp::new("id-none");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        assert_eq!(id_of(&dir.0), None);
        assert_eq!(file_id(""), None);
        assert_eq!(id_of(&dir.0.join("a/x")), None);
        #[cfg(unix)]
        assert_eq!(file_id("/dev/null"), None);
    }

    // Unix only: links need no rights there. A link whose target does not exist yet
    // names what its target text names: the open follows it after an earlier open
    // has made a folder on the way.
    #[cfg(unix)]
    #[test]
    fn file_id_follows_a_link_whose_target_is_missing() {
        use std::os::unix::fs::symlink;
        let dir = Temp::new("id-dangling");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("a"), b"a").unwrap();
        symlink("m/../a", dir.0.join("up")).unwrap();
        symlink("m/..", dir.0.join("uf")).unwrap();
        symlink("new", dir.0.join("l1")).unwrap();
        symlink("l1", dir.0.join("l2")).unwrap();
        symlink(dir.0.join("m/new"), dir.0.join("deep")).unwrap();
        symlink("m/../p", dir.0.join("q")).unwrap();
        symlink("m/../q", dir.0.join("p")).unwrap();
        let a = id_of(&dir.0.join("a"));
        assert!(is_existing(&a));
        assert_eq!(id_of(&dir.0.join("up")), a);
        assert_eq!(
            id_of(&dir.0.join("uf/a")),
            a,
            "the rest of the path after a link"
        );
        let new = id_of(&dir.0.join("new"));
        assert!(matches!(new, Some(FileId::New { .. })));
        assert_eq!(id_of(&dir.0.join("l1")), new);
        assert_eq!(id_of(&dir.0.join("l2")), new);
        assert_eq!(id_of(&dir.0.join("deep")), id_of(&dir.0.join("m/new")));
        assert_eq!(id_of(&dir.0.join("p")), None, "a loop of links ends");
        let entries = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(entries, 8, "nothing is made");
    }
}
