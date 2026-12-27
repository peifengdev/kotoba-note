//! Moving a file to the system Trash, where the user can put it back.

use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Returns where the file is now.
#[cfg(target_os = "macos")]
pub fn move_to_trash(path: &Path) -> Result<PathBuf> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let error = |message: String| Error::Trash {
        path: path.to_path_buf(),
        message,
    };
    let name = path
        .to_str()
        .ok_or_else(|| error("the name is not UTF-8".into()))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(name));
    let mut trashed = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut trashed))
        .map_err(|cause| error(cause.localizedDescription().to_string()))?;
    Ok(trashed
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()))
        .unwrap_or_default())
}

#[cfg(not(target_os = "macos"))]
pub fn move_to_trash(path: &Path) -> Result<PathBuf> {
    Err(Error::Trash {
        path: path.to_path_buf(),
        message: "only supported on macOS".into(),
    })
}
