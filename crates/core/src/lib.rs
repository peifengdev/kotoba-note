//! The logic of kotoba-note: notes, unsaved edits, sessions, files and search.
//!
//! This crate has no UI dependency, so everything in it can be tested without
//! opening a window.

pub mod autosave;
pub mod cache;
pub mod config;
pub mod disk;
mod error;
pub mod files;
pub mod find;
pub mod fuzzy;
mod item;
pub mod lines;
pub mod links;
pub mod markdown;
pub mod notes;
pub mod occurrence;
mod relocate;
pub mod save;
pub mod search;
pub mod session;
mod trash;
pub mod watch;

use std::path::PathBuf;

pub use config::short_path;
pub use error::{Error, Result};
pub use item::{Item, moved};
pub use trash::move_to_trash;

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
