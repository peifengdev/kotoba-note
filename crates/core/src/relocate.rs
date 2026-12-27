//! Moving the notes to another folder. Either all of them are there at the
//! end, or everything is where it was. No text is lost on the way: a note that
//! would take the place of another one leaves that one a name of its own.

use std::fs::{self, File, FileTimes};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::{Error, Result, save, trash};

enum Step {
    Renamed { from: PathBuf, to: PathBuf },
    Copied { from: PathBuf, to: PathBuf },
}

/// What has been moved so far.
#[derive(Default)]
pub struct Moves(Vec<Step>);

impl Moves {
    /// Moves a file. `spare` gives a free name for another file that has the
    /// name already.
    pub fn bring(&mut self, from: &Path, to: &Path, spare: impl FnOnce() -> PathBuf) -> Result<()> {
        if fs::symlink_metadata(to).is_ok() {
            let read = |path: &Path| fs::read(path).map_err(Error::io(path));
            if read(from)? == read(to)? {
                // It has been copied by hand before. That copy will do, and
                // this one stays.
                return Ok(());
            }
            self.rename(to, &spare()).map_err(Error::io(to))?;
        }
        // A link may point to a place beside it.
        if from.is_symlink() {
            return self.copy(from, to);
        }
        match self.rename(from, to) {
            Err(error) if error.kind() == ErrorKind::CrossesDevices => self.copy(from, to),
            renamed => renamed.map_err(Error::io(from)),
        }
    }

    fn rename(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        fs::rename(from, to)?;
        self.0.push(Step::Renamed {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        });
        Ok(())
    }

    fn copy(&mut self, from: &Path, to: &Path) -> Result<()> {
        let text = fs::read(from).map_err(Error::io(from))?;
        save::write(to, &text)?;
        self.0.push(Step::Copied {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
        });
        let check = || {
            // The list is in the order of these times.
            let edited = fs::metadata(from)?.modified()?;
            let copy = File::options().write(true).open(to)?;
            copy.set_times(FileTimes::new().set_modified(edited))?;
            match fs::read(to)? == text {
                true => Ok(()),
                false => Err(std::io::Error::other("the copy is not the same")),
            }
        };
        check().map_err(Error::io(to))
    }

    /// Puts everything back.
    pub fn undo(self) {
        for step in self.0.into_iter().rev() {
            // What cannot be put back stays where it is now.
            let _ = match step {
                Step::Renamed { from, to } => fs::rename(to, from),
                Step::Copied { from, to } if from.exists() => fs::remove_file(to),
                Step::Copied { .. } => Ok(()),
            };
        }
    }

    /// The originals of copies go to the Trash. One that cannot go there
    /// stays.
    pub fn finish(self) {
        for step in self.0 {
            if let Step::Copied { from, .. } = step {
                let _ = trash::move_to_trash(&from);
            }
        }
    }
}
