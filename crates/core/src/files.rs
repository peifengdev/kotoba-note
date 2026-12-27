//! Files in a workspace: listing a folder for the tree, reading a text for
//! the editor, and the file actions. Writing a text back is in [`crate::save`].

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// The largest file the editor types smoothly in, as measured.
pub const MAX_EDIT_BYTES: u64 = 4 * 1024 * 1024;

/// What a size is counted in. 1 KB is 1024 bytes, as in [`MAX_EDIT_BYTES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Bytes,
    Kilobytes,
    Megabytes,
    Gigabytes,
}

/// A size the way it reads best: "812" bytes, "12.4" or "128" of a larger
/// unit.
pub fn size(bytes: u64) -> (String, Unit) {
    const UNITS: [Unit; 4] = [
        Unit::Bytes,
        Unit::Kilobytes,
        Unit::Megabytes,
        Unit::Gigabytes,
    ];
    let mut amount = bytes as f64;
    let mut unit = 0;
    // From where it would round to 1000: "1.0 MB" rather than "1000 KB".
    while amount >= 999.5 && unit + 1 < UNITS.len() {
        amount /= 1024.;
        unit += 1;
    }
    let digits = if unit == 0 || amount >= 99.95 { 0 } else { 1 };
    (format!("{amount:.digits$}"), UNITS[unit])
}

/// One line of the file tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// The path from the workspace, with `/` between the parts.
    pub relative: String,
    pub is_dir: bool,
    /// Left out by `.gitignore`. Listed only when asked for.
    pub ignored: bool,
}

/// The place of `relative` in a workspace. A path that leaves the workspace
/// (`..`, or an absolute one) is refused.
pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf> {
    let path = Path::new(relative);
    let inside = path
        .components()
        .all(|component| matches!(component, Component::Normal(_)));
    if inside {
        Ok(root.join(path))
    } else {
        Err(refused(
            path,
            ErrorKind::InvalidInput,
            "not inside the workspace",
        ))
    }
}

/// `path` as seen from `root`, with `/` between the parts. Empty for the root
/// itself, `None` outside of it.
pub fn relative_to(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    Some(relative.to_string_lossy().into_owned())
}

/// What is directly in a folder: folders first, each group by name without
/// regard to case. `directory` is a path from the workspace, empty for the
/// workspace itself. `.git` is never listed.
pub fn list(root: &Path, directory: &str, show_ignored: bool) -> Result<Vec<Entry>> {
    let path = resolve(root, directory)?;
    let found = fs::read_dir(&path).map_err(Error::io(&path))?;

    // `ignore` knows the rules: it reads the `.gitignore` of the folders above
    // as well, and the user's own.
    let kept: HashSet<OsString> = walk(&path)
        .max_depth(Some(1))
        .build()
        .flatten()
        .filter(|entry| entry.depth() == 1)
        .map(|entry| entry.file_name().to_os_string())
        .collect();

    let mut entries: Vec<Entry> = found
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name();
            let ignored = !kept.contains(&file_name);
            if file_name == ".git" || (ignored && !show_ignored) {
                return None;
            }
            let name = file_name.to_string_lossy().into_owned();
            Some(Entry {
                relative: join(directory, &name),
                name,
                // Of what a symbolic link points at. A broken one is a file.
                is_dir: entry.path().is_dir(),
                ignored,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// Every file in a workspace that is not ignored, as paths from it, at most
/// `limit` of them.
pub fn all(root: &Path, limit: usize) -> Vec<String> {
    let mut files: Vec<String> = walk(root)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| !kind.is_dir()))
        .filter_map(|entry| relative_to(root, entry.path()))
        .take(limit)
        .collect();
    files.sort();
    files
}

pub(crate) fn walk(path: &Path) -> WalkBuilder {
    let mut walk = WalkBuilder::new(path);
    // `.gitignore` counts in a folder that is not a repository too, and a name
    // with a dot in front is a file like any other.
    walk.hidden(false).parents(true).require_git(false);
    walk
}

fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_owned()
    } else {
        format!("{directory}/{name}")
    }
}

/// Why a file is not edited here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotEditable {
    Missing,
    Directory,
    /// With its size in bytes.
    TooLarge(u64),
    /// Not text, or text that is not UTF-8.
    Binary,
    /// CRLF and LF in one file: it could not be written back unchanged.
    MixedLineEndings,
}

/// A text file as the editor has it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextFile {
    /// With `\n` at the end of every line.
    pub text: String,
    /// The file on disk has `\r\n` there.
    pub crlf: bool,
}

impl TextFile {
    /// `None` when the line endings are mixed.
    pub fn from_disk(text: &str) -> Option<Self> {
        let crlf = text.matches("\r\n").count();
        let newlines = text.matches('\n').count();
        let returns = text.matches('\r').count();
        if returns != crlf || (crlf > 0 && crlf != newlines) {
            return None;
        }
        Some(Self {
            text: if crlf > 0 {
                text.replace("\r\n", "\n")
            } else {
                text.to_owned()
            },
            crlf: crlf > 0,
        })
    }

    /// How many bytes the file has with `text` in it, which has `newlines`
    /// line ends.
    pub fn size_with(&self, text: usize, newlines: usize) -> u64 {
        let returns = if self.crlf { newlines } else { 0 };
        (text + returns) as u64
    }

    pub fn to_disk(&self) -> String {
        if self.crlf {
            self.text.replace('\n', "\r\n")
        } else {
            self.text.clone()
        }
    }
}

/// Reads a file for the editor. The inner error is for a file that can be
/// read but is not edited here.
pub fn open(path: &Path) -> Result<std::result::Result<TextFile, NotEditable>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if is_missing(&error) => return Ok(Err(NotEditable::Missing)),
        Err(error) => return Err(Error::io(path)(error)),
    };
    if metadata.is_dir() {
        return Ok(Err(NotEditable::Directory));
    }
    // Reading a pipe or a device could wait for ever.
    if !metadata.is_file() {
        return Ok(Err(NotEditable::Binary));
    }
    if metadata.len() > MAX_EDIT_BYTES {
        return Ok(Err(NotEditable::TooLarge(metadata.len())));
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if is_missing(&error) => return Ok(Err(NotEditable::Missing)),
        Err(error) => return Err(Error::io(path)(error)),
    };
    // A text has no zero byte. UTF-16 has them, and so do most other files.
    if bytes.contains(&0) {
        return Ok(Err(NotEditable::Binary));
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => TextFile::from_disk(&text).ok_or(NotEditable::MixedLineEndings),
        Err(_) => Err(NotEditable::Binary),
    })
}

/// The file, or a folder on the way to it, is not there.
fn is_missing(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Whether the user can give something this name. It is one name, not a path.
pub fn is_valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\0'])
}

/// Makes an empty file. An existing one is an error, never emptied.
pub fn create_file(folder: &Path, name: &str) -> Result<PathBuf> {
    let path = named(folder, name)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(Error::io(&path))?;
    Ok(path)
}

pub fn create_folder(folder: &Path, name: &str) -> Result<PathBuf> {
    let path = named(folder, name)?;
    DirBuilder::new().create(&path).map_err(Error::io(&path))?;
    Ok(path)
}

/// Gives a file or folder another name in the same folder. Never replaces
/// what has that name.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf> {
    let target = named(path.parent().unwrap_or(Path::new("/")), name)?;
    if target == path {
        return Ok(target);
    }
    // On a disk that ignores case, `A.md` is there when `a.md` is: that is the
    // same file, and only its name changes.
    if fs::symlink_metadata(&target).is_ok() && !is_same_file(path, &target) {
        return Err(refused(
            &target,
            ErrorKind::AlreadyExists,
            "that name is taken",
        ));
    }
    fs::rename(path, &target).map_err(Error::io(path))?;
    Ok(target)
}

#[cfg(unix)]
fn is_same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let identity = |path| fs::symlink_metadata(path).map(|data| (data.dev(), data.ino()));
    matches!((identity(a), identity(b)), (Ok(a), Ok(b)) if a == b)
        && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

fn named(folder: &Path, name: &str) -> Result<PathBuf> {
    let path = folder.join(name);
    if is_valid_name(name) {
        Ok(path)
    } else {
        Err(refused(&path, ErrorKind::InvalidInput, "not a file name"))
    }
}

fn refused(path: &Path, kind: ErrorKind, reason: &'static str) -> Error {
    Error::io(path)(std::io::Error::new(kind, reason))
}
