use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::notes::NoteId;

/// What a tab holds.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    Note(NoteId),
    /// A file of the user's, by its absolute path.
    File(PathBuf),
}

impl Item {
    pub fn note(&self) -> Option<&NoteId> {
        match self {
            Item::Note(id) => Some(id),
            Item::File(_) => None,
        }
    }

    pub fn file(&self) -> Option<&Path> {
        match self {
            Item::Note(_) => None,
            Item::File(path) => Some(path),
        }
    }
}

/// Where `path` is after `from`, the path itself or a folder above it, became
/// `to`. `None` when the change does not reach it.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    // Joining nothing would leave a slash at the end.
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_folder_takes_its_files_along() {
        let moved = |path: &str| moved(Path::new(path), Path::new("/w/a"), Path::new("/w/b"));
        assert_eq!(moved("/w/a"), Some("/w/b".into()));
        assert_eq!(moved("/w/a/x/y.md"), Some("/w/b/x/y.md".into()));
        assert_eq!(moved("/w/ab/y.md"), None);
    }
}
