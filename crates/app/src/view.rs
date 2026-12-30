//! The window: the tabs, the Notes list, and what the commands do. The texts
//! are in `documents`, the folders in `workspaces`; how it looks is in
//! `sidebar`, `tree_view`, `tabs` and `status`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{
    Copy, Cut, Editor, EditorState, GutterStyle, Paste, Redo, Search, SelectAll, Undo,
};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Div, Entity, ExternalPaths, FocusHandle, FontWeight, Pixels, ScrollHandle,
    SharedString, Subscription, Task, UniformListScrollHandle, WeakEntity, Window, div, point, px,
};
use jiff::ZonedDateTime;
use kotoba_note_core::Item;
use kotoba_note_core::autosave::{Autosave, Event};
use kotoba_note_core::cache::Cache;
use kotoba_note_core::config::{self, Config, ThemeChoice};
use kotoba_note_core::disk::Disk;
use kotoba_note_core::notes::{NoteId, Notes, Summary};
use kotoba_note_core::session::{self, Frame, Session, Sidebar, ViewMode};
use kotoba_note_core::watch::Root;
use rust_i18n::t;

use crate::commands::*;
use crate::documents::{notify, notify_failure};
use crate::editing::paste_lines;
use crate::find::Find;
use crate::go_to;
use crate::icons::{IconName, icon};
use crate::notes_list::{Entry, ListedFile};
use crate::preview::PreviewScroll;
use crate::search::SearchPanel;
use crate::settings::SettingsPanel;
use crate::tab::{Content, Kind, Tab, display_title, explain};
use crate::theme::{self, Role, UI_FONT, color};
use crate::workspaces::{FileKind, Place, Workspace};

/// How often "12 min ago" is brought up to date.
const AGE_REFRESH: Duration = Duration::from_secs(30);

pub struct AppView {
    pub notes: Arc<Notes>,
    pub cache: Arc<Cache>,
    pub autosave: Autosave,
    pub config_path: PathBuf,
    /// The commands of the window work while this or something in it has the
    /// focus.
    pub focus: FocusHandle,

    /// Never empty.
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// The closed tabs and where they were, the last one at the end.
    pub closed: Vec<(usize, session::Tab)>,
    pub tab_scroll: ScrollHandle,

    /// Every note, the last edited first. `None` until it has been read.
    pub list: Option<Vec<Summary>>,
    pub list_focus: FocusHandle,
    /// The note or file the keys of the list act on.
    pub list_selection: Option<Item>,
    pub list_expanded: bool,
    /// The files that are in the list with the notes.
    pub listed_files: Vec<ListedFile>,
    pub look_at_listed: Option<Task<()>>,

    pub workspaces: Vec<Workspace>,
    /// The line of the tree its keys act on.
    pub tree_cursor: Option<Place>,
    pub tree_focus: FocusHandle,
    pub tree_scroll: UniformListScrollHandle,
    /// Where to ask for other folders to be watched.
    pub watch_requests: Option<async_channel::Sender<Vec<Root>>>,
    /// The files with edits that are not in them, open or not.
    pub unsaved: HashSet<PathBuf>,
    pub go_to: WeakEntity<go_to::GoTo>,
    /// Kept when it closes, so that it opens again with the same query.
    pub search: Option<Entity<SearchPanel>>,
    /// The bar of ⌘F, from the first time it opens.
    pub find: Option<Find>,
    /// The settings, while they are open.
    pub settings: WeakEntity<SettingsPanel>,

    /// The texts that could not be kept, with the reason.
    pub save_failures: HashMap<Item, SharedString>,
    /// What the menu bar has the commands for.
    pub menu_for: Kind,
    /// The language the user chose. `None` follows the system.
    pub language: Option<String>,
    /// The editor is drawn behind the preview, for a command.
    pub editor_is_behind: bool,
    pub sidebar: Sidebar,
    pub theme: ThemeChoice,
    frame: Option<Frame>,
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    pub fn new(
        data_folder: PathBuf,
        config: Config,
        session: Session,
        requests: async_channel::Receiver<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let notes = Arc::new(Notes::new(config.notes_folder(&data_folder)));
        let cache = Arc::new(Cache::new(&data_folder));
        let (sender, events) = async_channel::unbounded();
        let autosave = Autosave::start(
            notes.clone(),
            cache.clone(),
            session::path(&data_folder),
            move |event| {
                let _ = sender.try_send(event);
            },
        );
        autosave.list();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.saved(event, window, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGE_REFRESH).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(paths) = requests.recv().await {
                let opened = this.update_in(cx, |this, window, cx| {
                    this.open_paths(&paths, window, cx);
                    cx.activate(true);
                    window.activate_window();
                });
                if opened.is_err() {
                    return;
                }
            }
        })
        .detach();

        let subscriptions = vec![
            cx.observe_window_bounds(window, |this, window, cx| {
                this.frame = Some(frame(window, cx));
                this.session_changed();
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    // Something else may have changed the folders meanwhile.
                    this.autosave.list();
                    this.look_at_listed_files(cx);
                    this.look_at_disk(window, cx);
                } else {
                    this.autosave.flush_soon();
                }
            }),
            cx.observe_window_appearance(window, |this, _, cx| {
                if this.theme == ThemeChoice::Auto {
                    theme::apply(this.theme, cx);
                    this.mark_found(cx);
                }
            }),
            // Logging out quits without the Quit command.
            cx.on_app_quit(|this, _| {
                this.session_changed();
                this.autosave.flush();
                async {}
            }),
        ];
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.may_quit(window, cx))
                .unwrap_or(true)
        });

        let mut this = Self {
            notes,
            cache,
            autosave,
            config_path: config::path(&data_folder),
            focus: cx.focus_handle(),
            tabs: Vec::new(),
            active: 0,
            closed: Vec::new(),
            tab_scroll: ScrollHandle::new(),
            list: None,
            list_focus: cx.focus_handle(),
            list_selection: None,
            list_expanded: false,
            listed_files: session
                .files_in_notes
                .into_iter()
                .map(ListedFile::new)
                .collect(),
            look_at_listed: None,
            workspaces: Vec::new(),
            tree_cursor: None,
            tree_focus: cx.focus_handle(),
            tree_scroll: UniformListScrollHandle::new(),
            watch_requests: None,
            unsaved: HashSet::new(),
            go_to: WeakEntity::new_invalid(),
            search: None,
            find: None,
            settings: WeakEntity::new_invalid(),
            save_failures: HashMap::new(),
            menu_for: Kind::Note,
            language: config.language,
            editor_is_behind: false,
            sidebar: session.sidebar,
            theme: config.theme,
            frame: session.window,
            _subscriptions: subscriptions,
        };
        for (ix, tab) in session.tabs.into_iter().enumerate() {
            // What was deleted while the app was closed has no tab any more.
            if tab.empty || this.is_there(&tab.item) {
                if ix <= session.active {
                    this.active = this.tabs.len();
                }
                if let Some(path) = tab.item.file() {
                    this.mark_unsaved(path, this.cache.contains(path));
                }
                this.tabs.push(Tab::restored(tab));
            }
        }
        if this.tabs.is_empty() {
            this.tabs.push(this.blank_tab());
        }
        this.activate(this.active, window, cx);
        this.look_at_listed_files(cx);
        this.start_workspaces(config.workspaces, session.expanded, window, cx);
        this
    }

    fn blank_tab(&self) -> Tab {
        Tab::new(Item::Note(self.notes.new_id(&ZonedDateTime::now())))
    }

    /// Whether there is a text to open: a note or file on disk, or edits of a
    /// file that is gone.
    fn is_there(&self, item: &Item) -> bool {
        match item {
            Item::Note(id) => self.notes.path(id).exists(),
            Item::File(path) => path.exists() || self.cache.contains(path),
        }
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn summary(&self, id: &NoteId) -> Option<&Summary> {
        self.list.as_ref()?.iter().find(|note| note.id == *id)
    }

    // Tabs

    /// Shows a tab and puts the cursor in it.
    pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix != self.active {
            self.rest(self.active, cx);
            self.autosave.flush_soon();
        }
        self.active = ix;
        self.wake(ix, window, cx);
        self.show_preview(cx);
        self.focus_text(window, cx);
        self.tab_changed(cx);
    }

    /// Another tab is in front, or this one shows something else.
    pub fn tab_changed(&mut self, cx: &mut Context<Self>) {
        self.show_active_tab();
        self.find_in_tab(cx);
        let kind = self.active_tab().kind();
        if self.menu_for != kind {
            self.menu_for = kind;
            set_menus(self.theme, kind, cx);
        }
        self.watch();
        self.session_changed();
        cx.notify();
    }

    /// Scrolls the strip to the tab in front.
    pub fn show_active_tab(&self) {
        if self.active == 0 {
            // All the way, with the space before the first tab.
            self.tab_scroll.set_offset(point(px(0.), px(0.)));
        } else {
            self.tab_scroll.scroll_to_item(self.active);
        }
    }

    pub fn focus_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active_tab();
        if tab.mode() == ViewMode::Preview
            && let Some(preview) = &tab.preview
        {
            let focus = preview.view.read(cx).focus_handle().clone();
            focus.focus(window, cx);
            return;
        }
        match tab.editor().cloned() {
            Some(editor) => editor.update(cx, |editor, cx| editor.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(self.blank_tab());
        self.activate(self.tabs.len() - 1, window, cx);
    }

    pub fn new_note_titled(&mut self, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.new_note(window, cx);
        if let Some(editor) = self.active_tab().editor().cloned() {
            editor.update(cx, |editor, cx| editor.insert(title.to_owned(), window, cx));
        }
    }

    /// Opens a file, or shows its tab if it is open.
    pub fn open_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.open(Item::File(path.to_path_buf()), window, cx);
    }

    /// Opens a note or file, or shows its tab if it is open.
    pub fn open(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.tabs.iter().position(|tab| tab.item == item);
        let ix = ix.unwrap_or_else(|| {
            self.tabs.push(Tab::new(item));
            self.tabs.len() - 1
        });
        self.activate(ix, window, cx);
    }

    pub fn file_tab(&self, path: &Path) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.is_file(path))
    }

    pub fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else {
            return;
        };
        if tab.empty && self.tabs.len() == 1 {
            return;
        }
        // The tab holds the only copy of what is not on disk. Waiting for the
        // disk also means that opening the note again reads all of it.
        let item = tab.item.clone();
        self.write_everything();
        if self.save_failures.contains_key(&item) {
            self.activate(ix, window, cx);
            return;
        }
        let tab = self.remove_tab(ix, window, cx);
        if self.is_unsaved(&tab) {
            let message = t!("tabs.closed_unsaved", name = tab.display_title()).into_owned();
            notify(message, window, cx);
        }
        if !tab.empty {
            self.closed.push((ix, tab.to_session()));
        }
        if let Item::Note(id) = item {
            self.autosave.closed(id);
        }
    }

    /// Takes a tab away and shows the one that takes its place.
    pub fn remove_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> Tab {
        let tab = self.tabs.remove(ix);
        if self.tabs.is_empty() {
            self.tabs.push(self.blank_tab());
        }
        let was_active = ix == self.active;
        if ix < self.active {
            self.active -= 1;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        if was_active {
            self.activate(self.active, window, cx);
        } else {
            self.tab_changed(cx);
        }
        tab
    }

    fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some((ix, tab)) = self.closed.pop() {
            let is_open = self.tabs.iter().any(|open| open.item == tab.item);
            // It may have been deleted since.
            if is_open || !self.is_there(&tab.item) {
                continue;
            }
            let ix = ix.min(self.tabs.len());
            self.tabs.insert(ix, Tab::restored(tab));
            if ix <= self.active {
                self.active += 1;
            }
            self.activate(ix, window, cx);
            return;
        }
    }

    pub fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let active = self.active_tab().item.clone();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.item == active)
            .unwrap_or(0);
        self.session_changed();
        cx.notify();
    }

    // Deleting

    pub fn ask_to_delete_item(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            Item::Note(id) => self.ask_to_delete(id, window, cx),
            Item::File(path) => {
                if let Some(place) = self.place_or_folder_of(&path) {
                    self.ask_to_trash(&place, window, cx);
                }
            }
        }
    }

    /// Asks, and then moves the note to the Trash.
    pub fn ask_to_delete(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.tabs.iter().position(|tab| tab.is_note(&id));
        // There is nothing in it to ask about.
        if let Some(ix) = open.filter(|ix| self.tabs[*ix].empty) {
            self.close_tab(ix, window, cx);
            return;
        }
        let title = match open {
            Some(ix) => self.tabs[ix].display_title(),
            None => display_title(self.summary(&id).and_then(|note| note.title.as_deref())),
        };
        // While the question is there, it has the focus.
        let in_list = self.list_focus.is_focused(window);
        let this = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, id) = (this.clone(), id.clone());
            alert
                .w(px(380.))
                .title(t!("delete.title", title = title).into_owned())
                .description(t!("delete.detail").into_owned())
                .show_cancel(true)
                .cancel_text(t!("delete.cancel"))
                .ok_text(t!("delete.confirm"))
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.delete(&id, in_list, window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, id: &NoteId, in_list: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.select_past(&Item::Note(id.clone()));
        // Its latest text goes to the Trash with it.
        self.autosave.delete(id.clone());
        if let Some(ix) = self.tabs.iter().position(|tab| tab.is_note(id)) {
            self.remove_tab(ix, window, cx);
            if in_list {
                self.list_focus.focus(window, cx);
            }
        }
        self.closed.retain(|(_, tab)| tab.item.note() != Some(id));
        self.save_failures.remove(&Item::Note(id.clone()));
        cx.notify();
    }

    // Saving

    /// The autosave thread has done something.
    fn saved(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Listed(Ok(list)) => self.list = Some(list),
            // The list stays as it was; the notes themselves report their own
            // failures.
            Event::Listed(Err(_)) => {}
            Event::Saved(summary) => {
                self.save_failures.remove(&Item::Note(summary.id.clone()));
                let list = self.list.get_or_insert_default();
                list.retain(|note| note.id != summary.id);
                let ix = list.partition_point(|note| note.edited > summary.edited);
                list.insert(ix, summary);
            }
            Event::Kept(path) => {
                if let Some(ix) = self.file_tab(&path) {
                    self.measure(ix, cx);
                }
                self.save_failures.remove(&Item::File(path));
            }
            Event::SaveFailed(item, error) => {
                self.save_failures.insert(item, error.reason().into());
            }
            Event::Removed(id) => {
                if let Some(list) = &mut self.list {
                    list.retain(|note| note.id != id);
                }
            }
            Event::DeleteFailed(_, error) => {
                notify_failure("status.delete_failed", &error, window, cx);
            }
            Event::FolderChanged(Ok(())) => self.notes_folder_changed(window, cx),
            Event::FolderChanged(Err(error)) => {
                notify_failure("settings.folder_failed", &error, window, cx);
            }
        }
        cx.notify();
    }

    /// Waits until everything is on disk, or known not to be.
    fn write_everything(&mut self) {
        let failures = self.autosave.flush().into_iter();
        self.save_failures = failures
            .map(|(item, error)| (item, error.reason().into()))
            .collect();
    }

    pub fn session_changed(&self) {
        self.autosave.session(Session {
            window: self.frame.clone(),
            sidebar: self.sidebar,
            tabs: self.tabs.iter().map(Tab::to_session).collect(),
            active: self.active,
            expanded: self
                .workspaces
                .iter()
                .map(|workspace| {
                    let expanded = workspace.tree.expanded.iter().cloned();
                    (workspace.root.clone(), expanded.collect())
                })
                .collect(),
            files_in_notes: self
                .listed_files
                .iter()
                .map(|file| file.kept.clone())
                .collect(),
        });
    }

    /// Writes everything. When that fails, asks before the text is lost, and
    /// says no for now.
    fn may_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.session_changed();
        self.write_everything();
        let Some(error) = self.save_failures.values().next().cloned() else {
            return true;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            alert
                .w(px(380.))
                .title(t!("quit.title").into_owned())
                .description(t!("quit.detail", error = error).into_owned())
                .show_cancel(true)
                .cancel_text(t!("quit.cancel"))
                .ok_text(t!("quit.confirm"))
                .on_ok(|_, _, cx| {
                    cx.quit();
                    true
                })
        });
        cx.notify();
        false
    }

    // The sidebar and the theme

    pub fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.hidden = !self.sidebar.hidden;
        let in_sidebar = self.list_focus.is_focused(window) || self.tree_focus.is_focused(window);
        if self.sidebar.hidden && in_sidebar {
            self.focus_text(window, cx);
        }
        self.session_changed();
        cx.notify();
    }

    pub fn resize_sidebar(&mut self, width: f32, cx: &mut Context<Self>) {
        let width = width.round().clamp(Sidebar::MIN_WIDTH, Sidebar::MAX_WIDTH);
        if self.sidebar.width != width {
            self.sidebar.width = width;
            self.session_changed();
            cx.notify();
        }
    }

    /// Goes to the file in the tree, or else to the Notes list. From one of
    /// them it goes to the other.
    fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.hidden = false;
        self.session_changed();
        cx.notify();
        let file = self.active_tab().item.file().map(Path::to_path_buf);
        let to_tree = if self.list_focus.is_focused(window) {
            !self.workspaces.is_empty()
        } else {
            let in_workspace = |path: &PathBuf| self.place_of(path).is_some();
            !self.tree_focus.is_focused(window) && file.as_ref().is_some_and(in_workspace)
        };
        if to_tree {
            let revealed = file.is_some_and(|file| self.reveal(&file, cx));
            if !revealed && self.tree_cursor.is_none() {
                self.move_in_tree(true, cx);
            }
            self.tree_focus.focus(window, cx);
            return;
        }
        let shown = self.shown_entries();
        let active = &self.active_tab().item;
        let selected = shown.iter().find(|entry| entry.is(active));
        self.list_selection = selected.or(shown.first()).map(Entry::item);
        self.list_focus.focus(window, cx);
    }

    fn move_in_list(&mut self, down: bool, cx: &mut Context<Self>) {
        let selected = self.list_selection.as_ref();
        let is_selected = |entry: &Entry| selected.is_some_and(|item| entry.is(item));
        // Past the last one of the short list are the others.
        let shown = self.shown_entries();
        if down && shown.last().is_some_and(is_selected) {
            self.list_expanded |= shown.len() < self.entries().len();
        }
        let shown = self.shown_entries();
        let at = shown.iter().position(is_selected);
        let next = match (at, down) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(shown.len().saturating_sub(1)),
            (Some(at), false) => at.saturating_sub(1),
        };
        self.list_selection = shown.get(next).map(Entry::item);
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeChoice, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = theme;
        theme::apply(theme, cx);
        self.mark_found(cx);
        set_menus(theme, self.menu_for, cx);
        let saved = config::save_theme(&self.config_path, theme);
        self.report_unsaved_setting(saved, window, cx);
        cx.notify();
    }

    /// Says above the editor that the file on disk is another one now.
    fn render_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let notice = self.active_tab().file.notice.as_ref()?;
        let title = match notice {
            Disk::Deleted => t!("disk.deleted"),
            _ => t!("disk.changed"),
        };
        let detail: SharedString = match notice {
            Disk::Conflicts(1) => t!("disk.conflict").into_owned().into(),
            Disk::Conflicts(count) => t!("disk.conflicts", count = count).into_owned().into(),
            Disk::Deleted => t!("disk.deleted_detail").into_owned().into(),
            Disk::NotEditable(reason) => explain(*reason),
            _ => t!("disk.merges").into_owned().into(),
        };
        let use_disk = match notice {
            Disk::Deleted => t!("disk.discard"),
            _ => t!("disk.use_disk"),
        };
        Some(
            h_flex()
                .id("notice")
                .flex_none()
                .role(gpui_kit::Role::Alert)
                .aria_label(format!("{title}. {detail}"))
                .mx(px(14.))
                .mt(px(12.))
                .px(px(14.))
                .py(px(10.))
                .gap(px(12.))
                .rounded(px(10.))
                .bg(color(Role::NoticeSoft))
                .child(icon(IconName::TriangleAlert).text_color(color(Role::Notice)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(Role::Notice))
                                .child(title.into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(color(Role::TextSecondary))
                                .child(detail),
                        ),
                )
                .when(self.can_save_mine(), |row| {
                    row.child(
                        Button::new("save-mine")
                            .outline()
                            .label(t!("disk.save_mine"))
                            .tooltip_with_action(t!("disk.save_mine"), &SaveMine, None)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_mine(window, cx)),
                            ),
                    )
                })
                .child(
                    Button::new("use-disk")
                        .outline()
                        .label(use_disk.clone())
                        .tooltip_with_action(use_disk, &UseDisk, None)
                        .on_click(cx.listener(|this, _, window, cx| this.use_disk(window, cx))),
                ),
        )
    }

    /// The room beside the sidebar.
    pub fn text_width(&self, window: &Window) -> Pixels {
        let sidebar = match self.sidebar.hidden {
            true => 0.,
            false => self.sidebar.width,
        };
        window.viewport_size().width - px(sidebar)
    }

    fn render_editor(&self, editor: &Entity<EditorState>, cx: &Context<Self>) -> Div {
        let tab = self.active_tab();
        let font = theme::editor_font();
        let is_empty_note = tab.item.note().is_some() && editor.read(cx).text().len() == 0;
        let is_read_only = tab.is_read_only();
        let pasted = editor.downgrade();
        let text = div()
            .relative()
            .flex_1()
            .min_h_0()
            .pt(px(10.))
            .key_context(TEXT_CONTEXT)
            .on_action(cx.listener(|this, _: &Copy, window, cx| this.copy_lines(window, cx)))
            .capture_action(cx.listener(|this, _: &Cut, window, cx| this.cut_lines(window, cx)))
            .capture_any_mouse_down(
                cx.listener(|this, event, window, cx| this.add_cursor(event, window, cx)),
            )
            .child(
                Editor::new(editor)
                    .readonly(is_read_only)
                    .h_full()
                    .bordered(false)
                    .font_family(font.family)
                    .text_size(px(font.size))
                    .line_height(px(theme::line_height()))
                    .gutter_style(GutterStyle::default().with_gap(px(16.)))
                    .on_paste(move |item, window, cx| {
                        let paste = |editor: &mut EditorState, cx: &mut Context<EditorState>| {
                            paste_lines(editor, item, window, cx)
                        };
                        pasted.update(cx, paste).unwrap_or(false)
                    })
                    // The component's own menu also has entries for code.
                    .context_menu(move |menu, _, _| {
                        let copy = (t!("menu.copy"), Box::new(Copy));
                        let menu = match is_read_only {
                            true => menu.menu(copy.0, copy.1),
                            false => menu
                                .menu(t!("menu.cut"), Box::new(Cut))
                                .menu(copy.0, copy.1)
                                .menu(t!("menu.paste"), Box::new(Paste)),
                        };
                        menu.separator()
                            .menu(t!("menu.select_all"), Box::new(SelectAll))
                    })
                    .aria_label(tab.display_title()),
            )
            .children(self.render_find_marks(cx))
            .when(is_empty_note, |area| {
                area.child(
                    h_flex()
                        .absolute()
                        .left(px(20.))
                        .bottom(px(18.))
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(color(Role::TextSecondary))
                        .child(
                            div()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(color(Role::BorderStrong))
                                .text_size(px(11.))
                                .child("⌘N"),
                        )
                        .child(t!("note.new").into_owned()),
                )
            });
        let is_shown = tab.mode() != ViewMode::Preview;
        v_flex()
            .size_full()
            .children(self.render_find(cx).filter(|_| is_shown))
            .child(text)
    }

    /// Whether ⌘S alone does not settle it.
    fn can_save_mine(&self) -> bool {
        matches!(
            self.active_tab().file.notice,
            Some(Disk::Conflicts(_) | Disk::NotEditable(_))
        )
    }

    /// What is below the tabs.
    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The first tab runs down into the corner, so it is round only when
        // another tab is in front.
        let round = !self.sidebar.hidden && self.active > 0;
        v_flex()
            .flex_1()
            .min_h_0()
            .bg(color(Role::Surface))
            .when(round, |body| body.rounded_tl(px(10.)))
            .children(self.render_notice(cx))
            .child(self.render_text(window, cx))
    }

    fn render_text(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tab = self.active_tab();
        let area = div().relative().flex_1().min_h_0();
        let path = tab.item.file().map(Path::to_path_buf);
        match &tab.content {
            Content::Open { editor, .. } => match tab.mode() {
                ViewMode::Edit => area.child(self.render_editor(editor, cx)),
                mode => {
                    let width = self.text_width(window);
                    let area = area.child(self.render_placement(cx));
                    if mode == ViewMode::Preview {
                        area.when(self.editor_is_behind, |area| {
                            let editor = self.render_editor(editor, cx);
                            area.child(div().absolute().inset_0().child(editor))
                        })
                        .child(self.render_preview(width, cx))
                    } else {
                        let side = || div().flex_1().w_0().h_full();
                        area.child(
                            h_flex()
                                .size_full()
                                .items_stretch()
                                .child(side().child(self.render_editor(editor, cx)))
                                .child(div().flex_none().w(px(1.)).bg(color(Role::Border)))
                                .child(side().child(self.render_preview(width * 0.5, cx))),
                        )
                    }
                }
            },
            Content::Unreadable(reason) => area.child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .when(path.is_none(), |area| {
                        area.child(t!("note.unreadable").into_owned())
                    })
                    .child(
                        div()
                            .when(path.is_none(), |reason| {
                                reason.text_size(px(12.)).text_color(color(Role::TextMuted))
                            })
                            .child(reason.clone()),
                    )
                    .children(path.map(|path| {
                        Button::new("open-elsewhere")
                            .outline()
                            .mt(px(8.))
                            .label(t!("file.open_elsewhere"))
                            .tooltip_with_action(t!("file.open_elsewhere"), &OpenElsewhere, None)
                            .on_click(move |_, _, cx| cx.open_with_system(&path))
                    })),
            ),
            // The tab in front is always woken.
            Content::Asleep | Content::Resting(_) => area,
        }
    }
}

fn frame(window: &Window, cx: &gpui_kit::App) -> Frame {
    let bounds = window.window_bounds().get_bounds();
    Frame {
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        display: window
            .display(cx)
            .and_then(|display| display.uuid().ok())
            .map(|uuid| uuid.to_string()),
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A command without a handler is grey in the menu bar.
        let tab = self.active_tab();
        let is_note = tab.item.note().is_some();
        let has_place = self.current_place(window).is_some();
        let unsaved = self.is_unsaved(tab);
        let is_markdown = tab.is_markdown() && !tab.is_unreadable();
        let can_read_only = tab.kind() == Kind::Text && !tab.is_unreadable();
        let mode = tab.mode();
        h_flex()
            .id("app")
            .track_focus(&self.focus)
            // A click between the controls, for example to move the window,
            // leaves the focus where it is, so that typing goes on.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .size_full()
            .items_stretch()
            .bg(color(Role::Ground))
            .text_color(color(Role::Text))
            .font_family(UI_FONT)
            .text_size(px(13.))
            .line_height(gpui_kit::relative(1.35))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| this.new_note(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| {
                    this.close_tab(this.active, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &ReopenTab, window, cx| this.reopen_tab(window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                this.activate((this.active + 1) % this.tabs.len(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                let count = this.tabs.len();
                this.activate((this.active + count - 1) % count, window, cx)
            }))
            .on_action(cx.listener(|this, SelectTab(ix): &SelectTab, window, cx| {
                if *ix < this.tabs.len() {
                    this.activate(*ix, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &Open, window, cx| this.ask_to_open(window, cx)))
            .on_action(cx.listener(|this, _: &GoTo, window, cx| this.go_to(window, cx)))
            .on_action(cx.listener(|this, _: &SearchWorkspaces, window, cx| {
                this.search_workspaces(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .when(self.can_save_mine(), |app| {
                app.on_action(
                    cx.listener(|this, _: &SaveMine, window, cx| this.save_mine(window, cx)),
                )
            })
            .when(unsaved, |app| {
                app.on_action(cx.listener(|this, _: &UseDisk, window, cx| {
                    // The notice has already said what this does.
                    match this.active_tab().file.notice {
                        Some(_) => this.use_disk(window, cx),
                        None => this.ask_to_discard(window, cx),
                    }
                }))
            })
            .when(is_markdown || can_read_only, |app| {
                app.on_action(cx.listener(|this, _: &TogglePreview, window, cx| {
                    this.toggle_preview(window, cx)
                }))
            })
            .when(is_markdown, |app| {
                app.on_action(
                    cx.listener(|this, _: &ToggleSplit, window, cx| this.toggle_split(window, cx)),
                )
            })
            .when(is_markdown && mode != ViewMode::Preview, |app| {
                app.on_action(
                    cx.listener(|this, _: &ToggleTask, window, cx| this.toggle_task(window, cx)),
                )
            })
            .when(is_markdown && mode != ViewMode::Edit, |app| {
                app.on_action(cx.listener(|this, _: &Undo, window, cx| {
                    this.pass_to_editor(Box::new(Undo), window, cx)
                }))
                .on_action(cx.listener(|this, _: &Redo, window, cx| {
                    this.pass_to_editor(Box::new(Redo), window, cx)
                }))
                .on_action(cx.listener(|this, _: &PreviewUp, _, cx| {
                    this.scroll_preview(PreviewScroll::Lines(-1.), cx)
                }))
                .on_action(cx.listener(|this, _: &PreviewDown, _, cx| {
                    this.scroll_preview(PreviewScroll::Lines(1.), cx)
                }))
                .on_action(cx.listener(|this, _: &PreviewPageUp, _, cx| {
                    this.scroll_preview(PreviewScroll::Pages(-1.), cx)
                }))
                .on_action(cx.listener(|this, _: &PreviewPageDown, _, cx| {
                    this.scroll_preview(PreviewScroll::Pages(1.), cx)
                }))
                .on_action(cx.listener(|this, _: &PreviewStart, _, cx| {
                    this.scroll_preview(PreviewScroll::Start, cx)
                }))
                .on_action(cx.listener(|this, _: &PreviewEnd, _, cx| {
                    this.scroll_preview(PreviewScroll::End, cx)
                }))
            })
            .when(mode != ViewMode::Preview, |app| {
                app.on_action(
                    cx.listener(|this, _: &SelectNextOccurrence, _, cx| this.select_next(cx)),
                )
                .on_action(cx.listener(|this, _: &SelectAllOccurrences, _, cx| {
                    this.select_all_occurrences(cx)
                }))
                .on_action(cx.listener(|this, _: &SplitIntoLines, _, cx| this.split_into_lines(cx)))
                .on_action(
                    cx.listener(|this, _: &Search, window, cx| this.open_find(false, window, cx)),
                )
                .when(!tab.is_read_only(), |app| {
                    app.on_action(cx.listener(|this, _: &FindAndReplace, window, cx| {
                        this.open_find(true, window, cx)
                    }))
                })
                .when(self.open_find_bar().is_some(), |app| {
                    app.on_action(cx.listener(|this, _: &FindNext, _, cx| this.find_next(true, cx)))
                        .on_action(
                            cx.listener(|this, _: &FindPrevious, _, cx| this.find_next(false, cx)),
                        )
                })
            })
            .when(is_note, |app| {
                app.on_action(cx.listener(|this, _: &DeleteNote, window, cx| {
                    if let Some(id) = this.active_tab().item.note().cloned() {
                        this.ask_to_delete(id, window, cx)
                    }
                }))
            })
            .when(has_place, |app| {
                app.on_action(cx.listener(|this, _: &Rename, window, cx| {
                    if let Some(place) = this.current_place(window) {
                        this.ask_to_rename(&place, window, cx)
                    }
                }))
                .on_action(cx.listener(|this, _: &MoveToTrash, window, cx| {
                    if let Some(place) = this.current_place(window) {
                        this.ask_to_trash(&place, window, cx)
                    }
                }))
                .on_action(cx.listener(|this, _: &Reveal, window, cx| {
                    if let Some(place) = this.current_place(window) {
                        cx.reveal_path(&place.path())
                    }
                }))
                .on_action(cx.listener(|this, _: &CopyPath, window, cx| {
                    if let Some(place) = this.current_place(window) {
                        this.copy_path(&place.path(), cx)
                    }
                }))
                .on_action(cx.listener(|this, _: &KeepInNotes, window, cx| {
                    let place = this.current_place(window);
                    if let Some(place) = place.filter(|place| this.folder_state(place).is_none()) {
                        this.toggle_listed(&place.path(), cx)
                    }
                }))
                .on_action(cx.listener(|this, _: &OpenElsewhere, window, cx| {
                    if let Some(place) = this.current_place(window) {
                        cx.open_with_system(&place.path())
                    }
                }))
            })
            .on_action(cx.listener(|this, _: &TreeUp, _, cx| this.move_in_tree(false, cx)))
            .on_action(cx.listener(|this, _: &TreeDown, _, cx| this.move_in_tree(true, cx)))
            .on_action(cx.listener(|this, _: &TreeActivate, window, cx| {
                this.activate_selected_place(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &TreeExpand, window, cx| {
                    this.open_selected_place(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &TreeCollapse, _, cx| this.close_selected_place(cx)))
            .on_action(cx.listener(|this, _: &TreeShowIgnored, _, cx| {
                if let Some(place) = this.tree_cursor.clone() {
                    this.toggle_ignored(&place.root, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &TreeNewFile, window, cx| {
                if let Some(place) = this.tree_cursor.clone() {
                    this.ask_for_new(FileKind::File, &place, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &TreeNewFolder, window, cx| {
                if let Some(place) = this.tree_cursor.clone() {
                    this.ask_for_new(FileKind::Folder, &place, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &TreeMoveUp, window, cx| {
                this.move_selected_workspace(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &TreeMoveDown, window, cx| {
                this.move_selected_workspace(true, window, cx)
            }))
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                this.open_paths(dropped.paths(), window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusSidebar, window, cx| this.focus_sidebar(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ListUp, _, cx| this.move_in_list(false, cx)))
            .on_action(cx.listener(|this, _: &ListDown, _, cx| this.move_in_list(true, cx)))
            .on_action(cx.listener(|this, _: &ListOpen, window, cx| {
                if let Some(item) = this.list_selection.clone() {
                    this.open(item, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ListDelete, window, cx| {
                if let Some(item) = this.list_selection.clone() {
                    this.ask_to_delete_item(item, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ListLeave, window, cx| this.focus_text(window, cx)))
            .on_action(cx.listener(|this, _: &Settings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, _: &NextTheme, window, cx| {
                this.set_theme(this.theme.next(), window, cx)
            }))
            .on_action(cx.listener(|this, SetTheme(theme): &SetTheme, window, cx| {
                this.set_theme(*theme, window, cx)
            }))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &Zoom, window, _| window.zoom_window()))
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                if this.may_quit(window, cx) {
                    cx.quit();
                }
            }))
            .when(!self.sidebar.hidden, |row| {
                row.child(self.render_sidebar(window, cx))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(self.render_tabs(window, cx))
                    .child(self.render_body(window, cx))
                    .child(self.render_status(cx)),
            )
    }
}
