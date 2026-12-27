//! The texts in the tabs: reading them, following what is typed, saving, and
//! following the disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{EditorState, InputEvent, Rope, RopeExt as _};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, px};
use kotoba_note_core::disk::{Disk, compare};
use kotoba_note_core::files::{self, NotEditable, TextFile};
use kotoba_note_core::notes::{self, Length};
use kotoba_note_core::save::{self, Outcome};
use kotoba_note_core::{Error, Item, occurrence};
use rust_i18n::t;

use crate::tab::{Content, FileState, Position, Tab, display_title, explain, file_name, is_same};
use crate::view::AppView;
use crate::{preview, syntax};

/// A text longer than this gives up its editor while its tab is not shown: a
/// 2 MB note takes about 100 MB in one. Its undo history goes with the editor.
const KEEP_EDITOR_BELOW: usize = 256 * 1024;

/// A file on its way into a tab.
struct Read {
    state: FileState,
    text: String,
    unsaved: bool,
}

impl AppView {
    // Reading

    /// A tab goes out of sight.
    pub fn rest(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ix) else {
            return;
        };
        if let Content::Open { editor, .. } = &tab.content {
            let text = editor.read(cx).text();
            if text.len() >= KEEP_EDITOR_BELOW {
                tab.content = Content::Resting(text.clone());
                tab.preview = None;
            }
        }
    }

    /// Gives a tab its editor.
    pub fn wake(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        if matches!(tab.content, Content::Asleep) {
            tab.preview = None;
        }
        let text = match (&tab.content, tab.item.clone()) {
            (Content::Open { .. } | Content::Unreadable(_), _) => return,
            (Content::Resting(text), _) => text.to_string(),
            (Content::Asleep, Item::Note(id)) => match self.notes.read(&id) {
                Ok(text) => text,
                Err(error) if error.is_not_found() => String::new(),
                Err(error) => {
                    let tab = &mut self.tabs[ix];
                    tab.title = Some(id.as_str().into());
                    tab.empty = false;
                    tab.content = Content::Unreadable(error.reason().into());
                    return;
                }
            },
            (Content::Asleep, Item::File(path)) => match self.read_file(&path) {
                Ok(read) => {
                    self.tabs[ix].file = read.state;
                    self.mark_unsaved(&path, read.unsaved);
                    read.text
                }
                Err(reason) => {
                    self.tabs[ix].content = Content::Unreadable(reason);
                    return;
                }
            },
        };
        let tab = &mut self.tabs[ix];
        if tab.item.note().is_some() {
            tab.title = notes::title(text.lines());
            tab.empty = notes::is_empty(&text);
        }
        let editor = new_editor(&tab.item, text, tab.position, window, cx);
        // The item of a tab can change, so the tab is found by its editor.
        let subscriptions = [
            cx.subscribe_in(
                &editor,
                window,
                |this, editor, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.text_changed(editor, window, cx),
                    InputEvent::Blur => this.autosave.flush_soon(),
                    InputEvent::PressEnter { .. } | InputEvent::Focus => {}
                },
            ),
            // Also told when only the cursor or the scrolling changed.
            cx.observe(&editor, |this, editor, cx| {
                this.position_changed(&editor, cx)
            }),
        ];
        tab.content = Content::Open {
            editor,
            _subscriptions: subscriptions,
        };
        self.measure(ix, cx);
    }

    /// Reads a file together with the edits that were not saved.
    fn read_file(&self, path: &Path) -> Result<Read, gpui_kit::SharedString> {
        let on_disk = files::open(path);
        let from_disk = |file: TextFile| Read {
            text: file.text.clone(),
            state: FileState {
                base: Arc::new(file),
                ..Default::default()
            },
            unsaved: false,
        };
        let Some(edit) = self.cache.read(path) else {
            return match on_disk {
                Ok(Ok(file)) => Ok(from_disk(file)),
                Ok(Err(reason)) => Err(explain(reason)),
                Err(error) => Err(error.reason().into()),
            };
        };
        let disk = match on_disk {
            Ok(on_disk) => compare(&edit.base, &edit.edited, on_disk),
            // Saving will meet the same error and say so.
            Err(_) => Disk::Unchanged,
        };
        Ok(match disk {
            Disk::Reload(file) => {
                self.autosave.forget_file(path.to_path_buf());
                from_disk(file)
            }
            disk => Read {
                state: FileState {
                    base: Arc::new(edit.base),
                    notice: (disk != Disk::Unchanged).then_some(disk),
                    ..Default::default()
                },
                text: edit.edited,
                unsaved: true,
            },
        })
    }

    /// Counts the words of a file that is read, not run. Off the main thread:
    /// it can be long.
    pub fn measure(&self, ix: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let Some(path) = tab.item.file().map(Path::to_path_buf) else {
            return;
        };
        let Some(text) = tab.text(cx).filter(|_| syntax::is_prose(&path)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let length = cx
                .background_spawn(async move { Length::of(&text.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(ix) = this.file_tab(&path) {
                    this.tabs[ix].file.length = Some(length);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Typing

    fn tab_with(&self, editor: &Entity<EditorState>) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.editor() == Some(editor))
    }

    fn text_changed(
        &mut self,
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tab_with(editor) else {
            return;
        };
        let text = editor.read(cx).text().clone();
        let tab = &mut self.tabs[ix];
        tab.version += 1;
        match tab.item.clone() {
            Item::Note(id) => {
                let title = notes::title(text.iter_lines().map(|line| line.to_string()));
                let retitled = tab.title != title;
                tab.title = title;
                // A text with a title is not empty; only without one is it
                // looked through.
                tab.empty = tab.title.is_none() && notes::is_empty(&text.to_string());
                self.autosave.edit(id, move || text.to_string());
                if retitled && ix == self.active {
                    // The tab has grown, or shrunk.
                    self.show_active_tab();
                }
            }
            Item::File(path) => {
                let base = tab.file.base.clone();
                if is_same(&text, &base.text) {
                    // Every edit has been undone.
                    if tab.file.notice.is_some() {
                        self.check_disk(ix, window, cx);
                    }
                    self.mark_unsaved(&path, false);
                    self.autosave.forget_file(path);
                } else {
                    self.mark_unsaved(&path, true);
                    self.autosave
                        .edit_file(path, base, move || text.to_string());
                }
            }
        }
        self.preview_changed(ix, cx);
        self.session_changed();
        cx.notify();
    }

    fn position_changed(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let position = position_of(editor.read(cx));
        if let Some(ix) = self.tab_with(editor)
            && self.tabs[ix].position != position
        {
            self.tabs[ix].position = position;
            self.session_changed();
            cx.notify();
        }
    }

    pub fn mark_unsaved(&mut self, path: &Path, unsaved: bool) {
        if !unsaved {
            self.unsaved.remove(path);
        } else if !self.unsaved.contains(path) {
            self.unsaved.insert(path.to_path_buf());
        }
    }

    pub fn is_unsaved(&self, tab: &Tab) -> bool {
        tab.item
            .file()
            .is_some_and(|path| self.unsaved.contains(path))
    }

    /// Puts another text into a tab. It can be undone while the tab has its
    /// editor.
    fn replace_text(&mut self, ix: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        let new = Rope::from(text);
        tab.version += 1;
        match &mut tab.content {
            Content::Open { editor, .. } => {
                let position = tab.position.carried(editor.read(cx).text(), &new);
                editor.update(cx, |editor, cx| {
                    editor.replace_all(text.to_owned(), window, cx);
                    let (start, end) = position.selection;
                    editor.set_selected_range_with_direction(start..end, position.reversed, cx);
                    editor.set_scroll_y_f64(position.scroll, cx);
                });
            }
            Content::Resting(old) => {
                tab.position = tab.position.carried(old, &new);
                *old = new;
            }
            Content::Asleep | Content::Unreadable(_) => {}
        }
    }

    /// ⌘D: selects the word at the cursor, and then the same text in more and
    /// more places.
    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_tab().editor().cloned() else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let mut selections = editor.selections();
            let places: Vec<_> = selections.iter().map(|(place, _)| place.clone()).collect();
            let text = editor.text().to_string();
            let Some(next) = occurrence::select_next(&text, &places) else {
                return;
            };
            // The word takes the place of the cursor in it.
            if places[0].is_empty() {
                selections.clear();
            }
            let line = editor.text().offset_to_position(next.start).line;
            selections.insert(0, (next, false));
            editor.set_selections(selections, cx);
            preview::reveal_line(editor, line as usize, cx);
        });
    }

    // Saving

    /// ⌘S: writes a file, or asks where to move a note.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        let tab = &self.tabs[ix];
        let path = match &tab.item {
            Item::Note(_) => return self.ask_where_to_move_note(window, cx),
            Item::File(path) => path.clone(),
        };
        let Some(text) = tab.text(cx) else {
            return;
        };
        if !self.is_unsaved(tab) && tab.file.notice.is_none() {
            return;
        }
        match save::save_text(&path, &tab.file.base, &text.to_string()) {
            Ok(Outcome::Saved { file, merged }) => {
                self.saved_file(ix, file, merged, window, cx);
            }
            Ok(Outcome::Undecided(disk)) => self.tabs[ix].file.notice = Some(disk),
            Err(error) => notify_failure("save.failed", &error, window, cx),
        }
        cx.notify();
    }

    /// "Save my version": over what is on disk.
    pub fn save_mine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        let tab = &self.tabs[ix];
        let (Some(path), Some(text)) = (tab.item.file(), tab.text(cx)) else {
            return;
        };
        match save::save_mine(path, &tab.file.base, &text.to_string()) {
            Ok(file) => self.saved_file(ix, file, false, window, cx),
            Err(error) => notify_failure("save.failed", &error, window, cx),
        }
        cx.notify();
    }

    fn saved_file(
        &mut self,
        ix: usize,
        file: TextFile,
        merged: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.take_over(ix, file, merged, window, cx);
        self.measure(ix, cx);
        self.look_at_listed_files(cx);
    }

    /// The tab now shows the file as it is on disk.
    fn take_over(
        &mut self,
        ix: usize,
        file: TextFile,
        merged: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[ix];
        let Some(path) = tab.item.file().map(Path::to_path_buf) else {
            return;
        };
        let file = Arc::new(file);
        tab.file.base = file.clone();
        tab.file.notice = None;
        tab.file.merged = merged;
        if !tab.text(cx).is_some_and(|text| is_same(&text, &file.text)) {
            self.replace_text(ix, &file.text, window, cx);
        }
        self.mark_unsaved(&path, false);
        self.save_failures.remove(&Item::File(path.clone()));
        self.autosave.forget_file(path);
    }

    /// "Use disk version": the edits go.
    pub fn use_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        let Some(path) = self.tabs[ix].item.file().map(Path::to_path_buf) else {
            return;
        };
        match files::open(&path) {
            Ok(Ok(file)) => self.take_over(ix, file, false, window, cx),
            Ok(Err(reason)) => {
                self.mark_unsaved(&path, false);
                self.save_failures.remove(&Item::File(path.clone()));
                self.autosave.forget_file(path);
                match reason {
                    NotEditable::Missing => {
                        self.remove_tab(ix, window, cx);
                    }
                    reason => {
                        let tab = &mut self.tabs[ix];
                        tab.file = FileState::default();
                        tab.content = Content::Unreadable(explain(reason));
                    }
                }
            }
            Err(error) => notify_failure("file.failed", &error, window, cx),
        }
        self.focus_text(window, cx);
        cx.notify();
    }

    /// Asks, and then goes back to the file on disk.
    pub fn ask_to_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active_tab();
        if !self.is_unsaved(tab) {
            return;
        }
        let name = tab.display_title();
        let this = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .w(px(380.))
                .title(t!("discard.title", name = name).into_owned())
                .description(t!("discard.detail").into_owned())
                .show_cancel(true)
                .cancel_text(t!("delete.cancel"))
                .ok_text(t!("discard.confirm"))
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.use_disk(window, cx));
                    true
                })
        });
    }

    // Following the disk

    /// Looks at the files of all tabs for which this is true.
    pub fn check_files(
        &mut self,
        concerned: impl Fn(&Path) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|tab| tab.item.file())
            .filter(|path| concerned(path))
            .map(Path::to_path_buf)
            .collect();
        for path in paths {
            if let Some(ix) = self.file_tab(&path) {
                self.check_disk(ix, window, cx);
            }
        }
    }

    /// Compares a tab with its file, off the main thread.
    fn check_disk(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let Some(path) = tab.item.file().map(Path::to_path_buf) else {
            return;
        };
        let (base, version) = (tab.file.base.clone(), tab.version);
        let text = tab.text(cx);
        cx.spawn_in(window, async move |this, cx| {
            let look = {
                let path = path.clone();
                let base = base.clone();
                async move {
                    let on_disk = files::open(&path)?;
                    Ok::<Disk, Error>(match (text, on_disk) {
                        (Some(text), on_disk) => compare(&base, &text.to_string(), on_disk),
                        (None, Ok(file)) => Disk::Reload(file),
                        (None, Err(NotEditable::Missing)) => Disk::Deleted,
                        (None, Err(reason)) => Disk::NotEditable(reason),
                    })
                }
            };
            // A file that cannot be reached for the moment has not changed.
            let Ok(disk) = cx.background_spawn(look).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(ix) = this.file_tab(&path) else {
                    return;
                };
                let tab = &this.tabs[ix];
                if tab.version == version && Arc::ptr_eq(&tab.file.base, &base) {
                    this.follow_disk(ix, disk, window, cx);
                } else {
                    // Something was typed or saved in between.
                    this.check_disk(ix, window, cx);
                }
            });
        })
        .detach();
    }

    fn follow_disk(&mut self, ix: usize, disk: Disk, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved = self.is_unsaved(&self.tabs[ix]);
        let tab = &mut self.tabs[ix];
        match (&tab.content, disk) {
            (_, Disk::Deleted) if !unsaved => {
                self.closed.push((ix, self.tabs[ix].to_session()));
                self.remove_tab(ix, window, cx);
            }
            // It is read when it is shown.
            (Content::Asleep, _) => {}
            (Content::Unreadable(_), _) => {
                tab.content = Content::Asleep;
                if ix == self.active {
                    let had_focus = self.focus.is_focused(window);
                    self.wake(ix, window, cx);
                    if had_focus {
                        self.focus_text(window, cx);
                    }
                }
            }
            (_, Disk::Unchanged) => tab.file.notice = None,
            (_, Disk::Reload(file)) => {
                self.take_over(ix, file, false, window, cx);
                self.measure(ix, cx);
            }
            (_, Disk::NotEditable(reason)) if !unsaved => {
                tab.file = FileState::default();
                tab.content = Content::Unreadable(explain(reason));
            }
            (_, disk) => tab.file.notice = Some(disk),
        }
        self.session_changed();
        cx.notify();
    }

    // Moving a note into a folder

    fn ask_where_to_move_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active_tab();
        let Some(id) = tab.item.note().cloned() else {
            return;
        };
        if tab.empty || tab.is_unreadable() {
            return;
        }
        // A colon is a slash to Finder, and neither can be in a name.
        let name = display_title(tab.title.as_deref()).replace(['/', ':'], "-");
        let folder = self.likely_folder();
        let answer = cx.prompt_for_new_path(&folder, Some(&format!("{name}.md")));
        cx.spawn_in(window, async move |this, cx| {
            // No answer means that the panel was cancelled.
            if let Ok(Ok(Some(path))) = answer.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.move_note(&id, &path, window, cx);
                });
            }
        })
        .detach();
    }

    /// Writes the note as a file and goes on with the file in the same tab.
    /// The note itself goes to the Trash, and the file takes its place in the
    /// Notes list. The panel has already asked before replacing a file.
    pub fn move_note(
        &mut self,
        id: &notes::NoteId,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tabs.iter().position(|tab| tab.is_note(id)) else {
            return;
        };
        let Some(text) = self.tabs[ix].text(cx).map(|text| text.to_string()) else {
            return;
        };
        // It is there already, and deleting the note would delete the file.
        let own = std::fs::canonicalize(self.notes.path(id));
        if own.is_ok_and(|own| std::fs::canonicalize(path).is_ok_and(|path| path == own)) {
            return;
        }
        if let Err(error) = save::write_shared(path, &text) {
            notify_failure("save.failed", &error, window, cx);
            return;
        }
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.autosave.delete(id.clone());
        self.closed.retain(|(_, tab)| tab.item.note() != Some(id));
        if self.file_tab(&path).is_some() {
            // The file that was replaced is open and follows the disk.
            self.remove_tab(ix, window, cx);
            self.open_file(&path, window, cx);
            self.check_files(|open| open == path, window, cx);
        } else {
            let tab = &mut self.tabs[ix];
            tab.item = Item::File(path.clone());
            tab.empty = false;
            tab.file.base = Arc::new(TextFile { text, crlf: false });
            set_language(tab, cx);
            self.measure(ix, cx);
            self.tab_changed(cx);
        }
        self.list_file(&path, cx);
        self.look_at_listed_files(cx);
    }
}

fn position_of(editor: &EditorState) -> Position {
    let range = editor.selected_range();
    Position {
        selection: (range.start, range.end),
        reversed: editor.is_selection_reversed(),
        scroll: editor.scroll_y_f64(),
    }
}

fn new_editor(
    item: &Item,
    text: String,
    position: Position,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<EditorState> {
    let (language, prose) = match item {
        Item::Note(_) => (syntax::MARKDOWN, true),
        Item::File(path) => (
            syntax::language_of(&file_name(path)).unwrap_or(syntax::PLAIN),
            syntax::is_prose(path),
        ),
    };
    let placeholder = match item {
        Item::Note(_) => t!("note.placeholder").into_owned(),
        Item::File(_) => String::new(),
    };
    cx.new(|cx| {
        let mut editor = EditorState::new(window, cx)
            .language(language)
            .line_number(true)
            .soft_wrap(prose)
            .folding(false)
            .placeholder(placeholder)
            .default_value(text);
        let (start, end) = position.selection;
        editor.set_selected_range_with_direction(start..end, position.reversed, cx);
        editor.set_scroll_y_f64(position.scroll, cx);
        editor
    })
}

/// After the name of a file changed, and with it perhaps its kind.
pub fn set_language(tab: &Tab, cx: &mut Context<AppView>) {
    if let (Some(path), Some(editor)) = (tab.item.file(), tab.editor()) {
        let language = syntax::language_of(&file_name(path)).unwrap_or(syntax::PLAIN);
        editor.update(cx, |editor, cx| editor.set_highlighter(language, cx));
    }
}

/// Says what did not work, and why.
pub fn notify_failure(what: &str, error: &Error, window: &mut Window, cx: &mut App) {
    let message = format!("{} {}", t!(what), error.reason());
    push_message(message, NotificationType::Error, window, cx);
}

/// Says something about what the user has just done.
pub fn notify(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    push_message(message, NotificationType::Info, window, cx);
}

/// A notification that a screen reader reads out.
fn push_message(
    message: impl Into<SharedString>,
    kind: NotificationType,
    window: &mut Window,
    cx: &mut App,
) {
    let message = message.into();
    let note = Notification::new()
        .with_type(kind)
        .content(move |_, _, _| LiveRegion::new("message", message.clone()).into_any_element());
    window.push_notification(note, cx);
}
