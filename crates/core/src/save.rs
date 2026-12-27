//! Writing a file so that a crash cannot leave half of it.

use std::fs::{OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use crate::disk::{self, Disk};
use crate::files::{self, NotEditable, TextFile};
use crate::{Error, Result};

/// In the name of a temporary file, between the real name and the process.
const TEMPORARY: &str = ".kotoba-note-";

/// Writes `text` to `path`, whatever is there now.
///
/// The text goes to a temporary file in the same folder, reaches the disk, and
/// is then renamed over the target. An existing file keeps its permissions,
/// tags and other attributes; a new one can be read only by the user.
pub fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    write_as(path, text.as_ref(), 0o600)
}

/// The same for a file of the user's own: a new one can be read by others, as
/// other editors leave it.
pub fn write_shared(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    write_as(path, text.as_ref(), 0o644)
}

fn write_as(path: &Path, text: &[u8], mode_if_new: u32) -> Result<()> {
    // Through a symbolic link, the file it points at is written and the link
    // stays.
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let folder = target.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder).map_err(Error::io(folder))?;

    let temporary = temporary_path(&target);
    let written = write_through(&target, &temporary, text, mode_if_new)
        .and_then(|()| std::fs::rename(&temporary, &target));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        Error::io(&target)(error)
    })
}

/// Hidden, so that a folder listing skips it, and with the process in its
/// name, so that two copies of the app do not write into each other's.
fn temporary_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    target.with_file_name(format!(".{name}{TEMPORARY}{}", std::process::id()))
}

/// Whether a path is one of the files that are only there during a write.
pub(crate) fn is_temporary(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().contains(TEMPORARY))
}

fn write_through(
    target: &Path,
    temporary: &Path,
    text: &[u8],
    mode_if_new: u32,
) -> std::io::Result<()> {
    let mut file = match OpenOptions::new().write(true).open(target) {
        // The rename would replace a file that must not be written; opening it
        // for writing has shown that it may be. Copying it first brings
        // everything along that is not its text.
        Ok(_) => {
            std::fs::copy(target, temporary)?;
            OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(temporary)?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(temporary)?;
            file.set_permissions(Permissions::from_mode(mode_if_new))?;
            file
        }
        Err(error) => return Err(error),
    };
    file.write_all(text)?;
    file.sync_all()
}

/// What came of saving a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved {
        /// The file as it is now.
        file: TextFile,
        /// Changes made on disk meanwhile are in it.
        merged: bool,
    },
    /// Nothing was written. The user has to choose.
    Undecided(Disk),
}

/// Saves a file that was read as `base` and then edited.
///
/// It is never overwritten blindly: if the file on disk is not `base` any
/// more, both sides are merged by line, and if they changed the same lines
/// nothing is written.
pub fn save_text(path: &Path, base: &TextFile, edited: &str) -> Result<Outcome> {
    let on_disk = files::open(path)?;
    let (text, crlf, merged) = match &on_disk {
        Ok(disk) if disk.text == base.text || disk.text == edited => {
            (edited.to_owned(), disk.crlf, false)
        }
        Ok(disk) => match disk::merge(&base.text, edited, &disk.text) {
            Ok(text) => (text, disk.crlf, true),
            Err(places) => return Ok(Outcome::Undecided(Disk::Conflicts(places))),
        },
        // Saving is how a deleted file comes back.
        Err(NotEditable::Missing) => (edited.to_owned(), base.crlf, false),
        Err(reason) => return Ok(Outcome::Undecided(Disk::NotEditable(*reason))),
    };
    let file = TextFile { text, crlf };
    write_shared(path, file.to_disk())?;
    Ok(Outcome::Saved { file, merged })
}

/// Saves the edited text over whatever is on disk. Only for when the user has
/// seen that there is a conflict and chose this.
pub fn save_mine(path: &Path, base: &TextFile, edited: &str) -> Result<TextFile> {
    let crlf = match files::open(path) {
        Ok(Ok(disk)) => disk.crlf,
        _ => base.crlf,
    };
    let file = TextFile {
        text: edited.to_owned(),
        crlf,
    };
    write_shared(path, file.to_disk())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_new_file_is_private_and_its_folder_is_made() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("notes/a.md");
        write(&path, "text").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "text");
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn an_existing_file_keeps_its_permissions() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.md");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        write(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(mode(&path), 0o644);
    }

    #[test]
    fn a_new_file_of_the_users_own_can_be_read_by_others() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.md");
        write_shared(&path, "text").unwrap();
        assert_eq!(mode(&path), 0o644);
    }

    /// The rename alone would get around the permission.
    #[test]
    fn a_read_only_file_is_not_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.md");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, Permissions::from_mode(0o444)).unwrap();
        assert!(write(&path, "new").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_link_stays_a_link() {
        let folder = tempfile::tempdir().unwrap();
        let (real, link) = (folder.path().join("real.md"), folder.path().join("link.md"));
        std::fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    }

    #[test]
    fn a_failed_write_leaves_the_file_and_no_temporary_one() {
        let folder = tempfile::tempdir().unwrap();
        // A folder in the way: the rename over it fails.
        let path = folder.path().join("a.md");
        std::fs::create_dir(&path).unwrap();
        assert!(write(&path, "text").is_err());
        let names: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["a.md"]);
    }
}
