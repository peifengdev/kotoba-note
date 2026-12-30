//! One tab: a note or a file, with its text and where the cursor is in it.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::component::input::{EditorState, Rope, RopeExt as _, TextDecorationCollection};
use gpui_kit::{App, Entity, SharedString, Subscription};
use kotoba_note_core::Item;
use kotoba_note_core::disk::{Disk, LineMap};
use kotoba_note_core::files::{MAX_EDIT_BYTES, NotEditable, TextFile};
use kotoba_note_core::notes::{Length, NoteId};
use kotoba_note_core::session::{self, ViewMode};
use rust_i18n::t;

use crate::preview::{Preview, is_markdown};
use crate::theme::line_height;

/// Where the cursor is and how far the text is scrolled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub selection: (usize, usize),
    pub reversed: bool,
    pub scroll: f64,
}

impl Position {
    /// The same place after the text became `new`: the cursor stays on its
    /// line, and that line where it is on the screen.
    pub fn carried(self, old: &Rope, new: &Rope) -> Self {
        let map = LineMap::new(&old.to_string(), &new.to_string());
        let carry = |offset: usize| {
            let mut place = old.offset_to_position(offset.min(old.len()));
            let line = map.line(place.line as usize);
            let moved = line as f64 - f64::from(place.line);
            place.line = line as u32;
            (new.position_to_offset(&place).min(new.len()), moved)
        };
        let (start, moved) = carry(self.selection.0);
        let (end, _) = carry(self.selection.1);
        Self {
            selection: (start.min(end), start.max(end)),
            reversed: self.reversed,
            scroll: (self.scroll - moved * f64::from(line_height())).min(0.),
        }
    }
}

/// The text of a tab.
pub enum Content {
    /// Not read from disk yet.
    Asleep,
    /// A long text whose tab is not shown.
    Resting(Rope),
    Open {
        editor: Entity<EditorState>,
        /// What ⌘F found.
        marks: TextDecorationCollection,
        _subscriptions: [Subscription; 2],
    },
    /// There is no text to show, for this reason. The file is left alone.
    Unreadable(SharedString),
}

/// What there is to know about a file, but not about a note.
#[derive(Default)]
pub struct FileState {
    /// The file as it was last read or saved.
    pub base: Arc<TextFile>,
    /// The file on disk is another one now, and the text here has edits.
    pub notice: Option<Disk>,
    /// The last save brought in changes from disk.
    pub merged: bool,
    pub length: Option<Length>,
}

/// What a tab holds, as far as the commands for it differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Note,
    /// A Markdown file.
    Markdown,
    /// Any other file.
    Text,
}

pub struct Tab {
    pub item: Item,
    /// Of a note. A file is called by its name.
    pub title: Option<String>,
    /// A note with nothing in it, which is not kept when the tab closes.
    pub empty: bool,
    pub file: FileState,
    pub position: Position,
    pub content: Content,
    /// How it is shown. See [`Self::mode`] and [`Self::is_read_only`].
    pub mode: ViewMode,
    /// The line at the top of the preview while only the preview is shown.
    pub reading: Option<f64>,
    /// Made when it is first shown.
    pub preview: Option<Preview>,
    /// Counts the changes to the text, to tell whether an answer is still
    /// about the text it was asked for.
    pub version: u64,
}

impl Tab {
    pub fn new(item: Item) -> Self {
        Self {
            empty: item.note().is_some(),
            item,
            title: None,
            file: FileState::default(),
            position: Position::default(),
            content: Content::Asleep,
            mode: ViewMode::default(),
            reading: None,
            preview: None,
            version: 0,
        }
    }

    pub fn restored(tab: session::Tab) -> Self {
        Self {
            title: tab.title,
            empty: tab.empty,
            position: Position {
                selection: tab.selection,
                reversed: tab.reversed,
                scroll: tab.scroll,
            },
            mode: tab.mode,
            reading: tab.reading,
            ..Self::new(tab.item)
        }
    }

    pub fn to_session(&self) -> session::Tab {
        session::Tab {
            item: self.item.clone(),
            title: self.title.clone(),
            selection: self.position.selection,
            reversed: self.position.reversed,
            scroll: self.position.scroll,
            empty: self.empty,
            mode: self.mode,
            reading: self.reading,
        }
    }

    pub fn is_markdown(&self) -> bool {
        is_markdown(&self.item)
    }

    pub fn kind(&self) -> Kind {
        match &self.item {
            Item::Note(_) => Kind::Note,
            Item::File(_) if self.is_markdown() => Kind::Markdown,
            Item::File(_) => Kind::Text,
        }
    }

    /// How it is shown. Only Markdown has a preview.
    pub fn mode(&self) -> ViewMode {
        if self.is_markdown() {
            self.mode
        } else {
            ViewMode::Edit
        }
    }

    /// A text without a preview is shown for reading: it can be selected,
    /// copied and searched, and nothing typed changes it.
    pub fn is_read_only(&self) -> bool {
        !self.is_markdown() && self.mode == ViewMode::Preview
    }

    pub fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.content {
            Content::Open { editor, .. } => Some(editor),
            _ => None,
        }
    }

    pub fn marks(&self) -> Option<&TextDecorationCollection> {
        match &self.content {
            Content::Open { marks, .. } => Some(marks),
            _ => None,
        }
    }

    /// The text, if it has been read.
    pub fn text(&self, cx: &App) -> Option<Rope> {
        match &self.content {
            Content::Open { editor, .. } => Some(editor.read(cx).text().clone()),
            Content::Resting(text) => Some(text.clone()),
            Content::Asleep | Content::Unreadable(_) => None,
        }
    }

    pub fn is_note(&self, id: &NoteId) -> bool {
        self.item.note() == Some(id)
    }

    pub fn is_file(&self, path: &Path) -> bool {
        self.item.file() == Some(path)
    }

    pub fn is_unreadable(&self) -> bool {
        matches!(self.content, Content::Unreadable(_))
    }

    pub fn display_title(&self) -> SharedString {
        match &self.item {
            Item::Note(_) => display_title(self.title.as_deref()),
            Item::File(path) => file_name(path).into(),
        }
    }
}

pub fn display_title(title: Option<&str>) -> SharedString {
    match title {
        Some(title) => title.to_owned().into(),
        None => t!("note.untitled").into_owned().into(),
    }
}

pub fn file_name(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.to_string_lossy().into_owned(),
    }
}

/// Whether two texts are the same, without putting the first one together.
pub fn is_same(text: &Rope, other: &str) -> bool {
    text.len() == other.len() && *text == *other
}

/// Why a file is not edited here, in the user's language.
pub fn explain(reason: NotEditable) -> SharedString {
    const MEGABYTE: f64 = 1024. * 1024.;
    match reason {
        NotEditable::Missing => t!("file.missing"),
        NotEditable::Directory => t!("file.directory"),
        NotEditable::TooLarge(bytes) => t!(
            "file.too_large",
            size = format!("{:.1}", bytes as f64 / MEGABYTE),
            limit = MAX_EDIT_BYTES / 1024 / 1024
        ),
        NotEditable::Binary => t!("file.binary"),
        NotEditable::MixedLineEndings => t!("file.mixed"),
    }
    .into_owned()
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_and_the_screen_stay_on_the_line() {
        let old = Rope::from("one\ntwo\nthree\n");
        let new = Rope::from("zero\nhalf\none\ntwo\nthree\n");
        let position = Position {
            // "wo" on the second line.
            selection: (5, 7),
            reversed: true,
            scroll: -10.,
        };
        let carried = position.carried(&old, &new);
        assert_eq!(
            &new.to_string()[carried.selection.0..carried.selection.1],
            "wo"
        );
        assert!(carried.reversed);
        assert_eq!(carried.scroll, -10. - 2. * f64::from(line_height()));
        // And back.
        assert_eq!(carried.carried(&new, &old).selection, (5, 7));
    }

    #[test]
    fn a_cursor_past_the_end_comes_back_inside() {
        let position = Position {
            selection: (100, 100),
            ..Default::default()
        };
        let carried = position.carried(&Rope::from("one\ntwo"), &Rope::from("on"));
        assert_eq!(carried.selection, (2, 2));
    }
}
