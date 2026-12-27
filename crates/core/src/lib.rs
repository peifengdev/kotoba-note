//! The logic of kotoba-note: notes, unsaved edits, sessions, files and search.
//!
//! This crate has no UI dependency, so everything in it can be tested without
//! opening a window.

pub mod autosave;
pub mod config;
mod error;
pub mod notes;
pub mod save;
pub mod session;
mod trash;

use std::path::PathBuf;

pub use error::{Error, Result};

/// Overrides the folder the app keeps its files in. For tests and for trying
/// a build without touching the real notes.
pub const DATA_FOLDER_VARIABLE: &str = "KOTOBA_NOTE_DIR";

/// Where notes, the session and the config are kept.
pub fn data_folder() -> PathBuf {
    match std::env::var_os(DATA_FOLDER_VARIABLE) {
        Some(folder) => PathBuf::from(folder),
        None => home_folder().join("Library/Application Support/kotoba-note"),
    }
}

fn home_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}
