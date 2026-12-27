//! What the Notes list shows: the notes, and files. A note that was saved
//! into a folder stays in it, and a file that was opened by itself joins it,
//! so that neither is out of sight when its tab closes.

use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::{Context, SharedString};
use jiff::{Timestamp, ZonedDateTime};
use kotoba_note_core::Item;
use kotoba_note_core::notes::{self, Age, Summary};
use kotoba_note_core::session;

use crate::language;
use crate::tab::{display_title, file_name};
use crate::view::AppView;

/// How many notes the list shows before "Show all".
pub const RECENT: usize = 5;

/// A file in the Notes list.
pub struct ListedFile {
    pub kept: session::ListedFile,
    /// `None` while the file is not there. It is not shown then, and comes
    /// back with its disk.
    pub edited: Option<Timestamp>,
}

impl ListedFile {
    pub fn new(kept: session::ListedFile) -> Self {
        Self { kept, edited: None }
    }
}

/// A line of the Notes list.
#[derive(Clone, Copy)]
pub enum Entry<'a> {
    Note(&'a Summary),
    /// With the later of its last change and when it was put in the list.
    File(&'a Path, Timestamp),
}

impl Entry<'_> {
    pub fn item(&self) -> Item {
        match self {
            Entry::Note(note) => Item::Note(note.id.clone()),
            Entry::File(path, _) => Item::File(path.to_path_buf()),
        }
    }

    pub fn is(&self, item: &Item) -> bool {
        match (self, item) {
            (Entry::Note(note), Item::Note(id)) => note.id == *id,
            (Entry::File(path, _), Item::File(other)) => path == other,
            _ => false,
        }
    }

    fn time(&self) -> Timestamp {
        match self {
            Entry::Note(note) => note.edited,
            Entry::File(_, time) => *time,
        }
    }
}

impl AppView {
    /// The notes and the files with them, the latest first.
    pub fn entries(&self) -> Vec<Entry<'_>> {
        let notes = self.list.iter().flatten().map(Entry::Note);
        let files = self.listed_files.iter();
        let files = files.filter_map(|file| {
            let time = file.edited?.max(file.kept.since);
            Some(Entry::File(&file.kept.path, time))
        });
        let mut entries: Vec<_> = notes.chain(files).collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.time()));
        entries
    }

    /// The part of the entries the list shows now.
    pub fn shown_entries(&self) -> Vec<Entry<'_>> {
        let mut entries = self.entries();
        if !self.list_expanded {
            entries.truncate(RECENT);
        }
        entries
    }

    /// The title of an entry and what is said below it.
    pub fn describe(&self, entry: Entry, now: &ZonedDateTime) -> (SharedString, SharedString) {
        let age = language::age(Age::of(entry.time(), now));
        match entry {
            Entry::Note(note) => {
                // An open note may have changed since it was last written.
                let title = match self.tabs.iter().find(|tab| tab.is_note(&note.id)) {
                    Some(tab) => tab.display_title(),
                    None => display_title(note.title.as_deref()),
                };
                let length = language::length(note.length);
                (title, format!("{age} · {length}").into())
            }
            Entry::File(path, _) => {
                let folder = path.parent().map(file_name).unwrap_or_default();
                (file_name(path).into(), format!("{age} · {folder}").into())
            }
        }
    }

    /// The keys of the list go on with the entry after this one, which is
    /// about to leave it.
    pub fn select_past(&mut self, item: &Item) {
        if self.list_selection.as_ref() != Some(item) {
            return;
        }
        let shown = self.shown_entries();
        let ix = shown.iter().position(|entry| entry.is(item)).unwrap_or(0);
        let next = shown.get(ix + 1).or(ix.checked_sub(1).map(|ix| &shown[ix]));
        self.list_selection = next.map(Entry::item);
    }

    pub fn is_listed(&self, path: &Path) -> bool {
        self.listed_files.iter().any(|file| file.kept.path == path)
    }

    /// Puts a file in the Notes list, before the others. The file itself
    /// stays where it is.
    pub fn list_file(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.listed_files.retain(|file| file.kept.path != path);
        self.listed_files.push(ListedFile {
            kept: session::ListedFile {
                path: path.to_path_buf(),
                since: Timestamp::now(),
            },
            edited: notes::edited(path),
        });
        self.session_changed();
        cx.notify();
    }

    /// Puts a file in the Notes list, or takes it out.
    pub fn toggle_listed(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.is_listed(path) {
            self.list_file(path, cx);
            return;
        }
        self.select_past(&Item::File(path.to_path_buf()));
        self.listed_files.retain(|file| file.kept.path != path);
        self.session_changed();
        cx.notify();
    }

    /// Looks when the files in the list were last written, off the main
    /// thread.
    pub fn look_at_listed_files(&mut self, cx: &mut Context<Self>) {
        if self.listed_files.is_empty() {
            return;
        }
        let files = self.listed_files.iter();
        let paths: Vec<PathBuf> = files.map(|file| file.kept.path.clone()).collect();
        // A look that is still under way is given up for this one.
        self.look_at_listed = Some(cx.spawn(async move |this, cx| {
            let look = async move {
                let times = paths.into_iter().map(|path| (notes::edited(&path), path));
                times.collect::<Vec<_>>()
            };
            let times = cx.background_spawn(look).await;
            let _ = this.update(cx, |this, cx| {
                for (edited, path) in times {
                    let mut files = this.listed_files.iter_mut();
                    if let Some(file) = files.find(|file| file.kept.path == path) {
                        file.edited = edited;
                    }
                }
                cx.notify();
            });
        }));
    }
}
