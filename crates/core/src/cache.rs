//! The edit cache: the edits to files that were not saved yet, so that they
//! survive quitting and crashes.
//!
//! One JSON file for each edited file, named by the hash of its path.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::files::TextFile;
use crate::item::moved;
use crate::{Error, Result, save};

/// The unsaved edits to one file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub path: PathBuf,
    /// The file as it was read. Merging needs it.
    pub base: TextFile,
    pub edited: String,
}

/// Only what a list of the edited files needs.
#[derive(Deserialize)]
struct Header {
    path: PathBuf,
}

pub struct Cache {
    folder: PathBuf,
}

impl Cache {
    pub fn new(data_folder: &Path) -> Self {
        Self {
            folder: data_folder.join("cache"),
        }
    }

    fn place(&self, path: &Path) -> PathBuf {
        let hash = blake3::hash(path.as_os_str().as_encoded_bytes());
        self.folder.join(format!("{}.json", hash.to_hex()))
    }

    pub fn keep(&self, edit: &Edit) -> Result<()> {
        let text = serde_json::to_string(edit)
            .map_err(|error| Error::io(&edit.path)(std::io::Error::other(error)))?;
        save::write(&self.place(&edit.path), text)
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.place(path).exists()
    }

    /// The edits to a file. An entry that cannot be read counts as none.
    pub fn read(&self, path: &Path) -> Option<Edit> {
        let text = std::fs::read(self.place(path)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// The edits have been saved or thrown away.
    pub fn forget(&self, path: &Path) -> Result<()> {
        let place = self.place(path);
        match std::fs::remove_file(&place) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::io(place)(error))
            }
            _ => Ok(()),
        }
    }

    /// Every file with unsaved edits.
    pub fn files(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|kind| kind == "json"))
            .filter_map(|entry| {
                let text = std::fs::read(entry.path()).ok()?;
                let header: Header = serde_json::from_slice(&text).ok()?;
                Some(header.path)
            })
            .collect()
    }

    /// A file, or a folder with files in it, has been renamed.
    pub fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        for path in self.files() {
            let Some(new) = moved(&path, from, to) else {
                continue;
            };
            if let Some(edit) = self.read(&path) {
                self.keep(&Edit { path: new, ..edit })?;
                self.forget(&path)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(path: &str) -> Edit {
        Edit {
            path: path.into(),
            base: TextFile {
                text: "one\n".into(),
                crlf: true,
            },
            edited: "one\n二\n".into(),
        }
    }

    #[test]
    fn edits_come_back_and_can_be_forgotten() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path());
        let edit = edit("/w/メモ.md");
        assert_eq!(cache.read(&edit.path), None);
        cache.keep(&edit).unwrap();
        assert!(cache.contains(&edit.path));
        assert_eq!(cache.read(&edit.path), Some(edit.clone()));
        assert_eq!(cache.files(), std::slice::from_ref(&edit.path));
        cache.forget(&edit.path).unwrap();
        assert!(!cache.contains(&edit.path));
        // Forgetting twice is not an error.
        cache.forget(&edit.path).unwrap();
    }

    #[test]
    fn a_broken_entry_counts_as_none() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path());
        let edit = edit("/w/a.md");
        cache.keep(&edit).unwrap();
        std::fs::write(cache.place(&edit.path), "{\"path\": \"/w").unwrap();
        assert_eq!(cache.read(&edit.path), None);
        assert!(cache.files().is_empty());
    }

    #[test]
    fn a_renamed_folder_takes_its_edits_along() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(folder.path());
        cache.keep(&edit("/w/a/x.md")).unwrap();
        cache.keep(&edit("/w/c.md")).unwrap();
        cache.rename(Path::new("/w/a"), Path::new("/w/b")).unwrap();
        let mut files = cache.files();
        files.sort();
        assert_eq!(files, [PathBuf::from("/w/b/x.md"), "/w/c.md".into()]);
        assert_eq!(
            cache.read(Path::new("/w/b/x.md")).unwrap().edited,
            "one\n二\n"
        );
    }
}
