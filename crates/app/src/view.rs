//! The window: the open notes, and what the commands do to them. How it looks
//! is in `sidebar`, `tabs` and `status`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{
    Copy, Cut, Editor, EditorState, GutterStyle, InputEvent, Paste, Rope, RopeExt as _, SelectAll,
};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, FocusHandle, ScrollHandle, SharedString, Subscription, Window, div, point, px,
};
use jiff::ZonedDateTime;
use kotoba_note_core::autosave::{Autosave, Event};
use kotoba_note_core::config::{self, Config, ThemeChoice};
use kotoba_note_core::notes::{self, NoteId, Notes, Summary};
use kotoba_note_core::session::{self, Frame, Session, Sidebar};
use rust_i18n::t;

use crate::commands::*;
use crate::theme::{self, CODE_FONT, CODE_SIZE, Role, UI_FONT, color};

/// A text longer than this gives up its editor while its tab is not shown: a
/// 2 MB note takes about 100 MB in one. Its undo history goes with the editor.
const KEEP_EDITOR_BELOW: usize = 256 * 1024;
/// How often "12 min ago" is brought up to date.
const AGE_REFRESH: Duration = Duration::from_secs(30);

/// Where the cursor is and how far the text is scrolled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Position {
    selection: (usize, usize),
    reversed: bool,
    scroll: f64,
}

/// The text of a tab.
enum Content {
    /// Not read from disk yet.
    Asleep,
    /// A long text whose tab is not shown.
    Resting(Rope),
    Open {
        editor: Entity<EditorState>,
        _subscriptions: [Subscription; 2],
    },
    /// The file is there but cannot be read, for this reason. It is left alone.
    Unreadable(SharedString),
}

pub struct NoteTab {
    pub id: NoteId,
    pub title: Option<String>,
    /// There is nothing in it, so it is not kept when the tab closes.
    empty: bool,
    position: Position,
    content: Content,
}

impl NoteTab {
    fn new(id: NoteId) -> Self {
        Self {
            id,
            title: None,
            empty: true,
            position: Position::default(),
            content: Content::Asleep,
        }
    }

    fn restored(tab: session::Tab) -> Self {
        Self {
            id: tab.note,
            title: tab.title,
            empty: tab.empty,
            position: Position {
                selection: tab.selection,
                reversed: tab.reversed,
                scroll: tab.scroll,
            },
            content: Content::Asleep,
        }
    }

    fn to_session(&self) -> session::Tab {
        session::Tab {
            note: self.id.clone(),
            title: self.title.clone(),
            selection: self.position.selection,
            reversed: self.position.reversed,
            scroll: self.position.scroll,
            empty: self.empty,
        }
    }

    pub fn editor(&self) -> Option<&Entity<EditorState>> {
        match &self.content {
            Content::Open { editor, .. } => Some(editor),
            _ => None,
        }
    }

    pub fn is_unreadable(&self) -> bool {
        matches!(self.content, Content::Unreadable(_))
    }

    pub fn display_title(&self) -> SharedString {
        display_title(self.title.as_deref())
    }
}

pub fn display_title(title: Option<&str>) -> SharedString {
    match title {
        Some(title) => title.to_owned().into(),
        None => t!("note.untitled").into_owned().into(),
    }
}

pub struct AppView {
    notes: Arc<Notes>,
    autosave: Autosave,
    config_path: PathBuf,
    /// The commands of the window work while this or something in it has the
    /// focus.
    focus: FocusHandle,

    /// Never empty.
    pub tabs: Vec<NoteTab>,
    pub active: usize,
    /// The closed tabs and where they were, the last one at the end.
    closed: Vec<(usize, session::Tab)>,
    pub tab_scroll: ScrollHandle,

    /// Every note, the last edited first. `None` until it has been read.
    pub list: Option<Vec<Summary>>,
    pub list_focus: FocusHandle,
    /// The note the keys of the list act on.
    pub list_selection: Option<NoteId>,
    pub list_expanded: bool,

    /// The notes whose last write failed, with the reason.
    pub save_failures: HashMap<NoteId, SharedString>,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let notes = Arc::new(Notes::new(config.notes_folder(&data_folder)));
        let (sender, events) = async_channel::unbounded();
        let autosave = Autosave::start(notes.clone(), session::path(&data_folder), move |event| {
            let _ = sender.try_send(event);
        });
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

        let subscriptions = vec![
            cx.observe_window_bounds(window, |this, window, cx| {
                this.frame = Some(frame(window, cx));
                this.session_changed();
            }),
            cx.observe_window_activation(window, |this, window, _| {
                if window.is_window_active() {
                    // Something else may have changed the folder meanwhile.
                    this.autosave.list();
                } else {
                    this.autosave.flush_soon();
                }
            }),
            cx.observe_window_appearance(window, |this, _, cx| {
                if this.theme == ThemeChoice::Auto {
                    theme::apply(this.theme, cx);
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
            save_failures: HashMap::new(),
            sidebar: session.sidebar,
            theme: config.theme,
            frame: session.window,
            _subscriptions: subscriptions,
        };
        for (ix, tab) in session.tabs.into_iter().enumerate() {
            // A note deleted while the app was closed has no tab any more.
            if tab.empty || this.notes.path(&tab.note).exists() {
                if ix <= session.active {
                    this.active = this.tabs.len();
                }
                this.tabs.push(NoteTab::restored(tab));
            }
        }
        if this.tabs.is_empty() {
            this.tabs.push(this.blank_tab());
        }
        this.activate(this.active, window, cx);
        this
    }

    fn blank_tab(&self) -> NoteTab {
        NoteTab::new(self.notes.new_id(&ZonedDateTime::now()))
    }

    pub fn active_tab(&self) -> &NoteTab {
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
        self.focus_text(window, cx);
        self.show_active_tab();
        self.session_changed();
        cx.notify();
    }

    /// Scrolls the strip to the tab in front.
    fn show_active_tab(&self) {
        if self.active == 0 {
            // All the way, with the space before the first tab.
            self.tab_scroll.set_offset(point(px(0.), px(0.)));
        } else {
            self.tab_scroll.scroll_to_item(self.active);
        }
    }

    fn focus_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab().editor().cloned() {
            Some(editor) => editor.update(cx, |editor, cx| editor.focus(window, cx)),
            None => self.focus.focus(window, cx),
        }
    }

    /// A tab goes out of sight.
    fn rest(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ix) else {
            return;
        };
        if let Content::Open { editor, .. } = &tab.content {
            let text = editor.read(cx).text();
            if text.len() >= KEEP_EDITOR_BELOW {
                tab.content = Content::Resting(text.clone());
            }
        }
    }

    /// Gives a tab its editor.
    fn wake(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let text = match &tab.content {
            Content::Open { .. } | Content::Unreadable(_) => return,
            Content::Resting(text) => text.to_string(),
            Content::Asleep => match self.notes.read(&tab.id) {
                Ok(text) => text,
                Err(error) if error.is_not_found() => String::new(),
                Err(error) => {
                    let tab = &mut self.tabs[ix];
                    tab.title = Some(tab.id.as_str().into());
                    tab.empty = false;
                    tab.content = Content::Unreadable(error.reason().into());
                    return;
                }
            },
        };
        let id = tab.id.clone();
        let position = tab.position;
        let title = notes::title(text.lines());
        let empty = notes::is_empty(&text);
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx)
                .language("markdown")
                .line_number(true)
                .soft_wrap(true)
                .folding(false)
                .placeholder(t!("note.placeholder"))
                .default_value(text);
            let (start, end) = position.selection;
            editor.set_selected_range_with_direction(start..end, position.reversed, cx);
            editor.set_scroll_y_f64(position.scroll, cx);
            editor
        });
        let subscriptions = [
            cx.subscribe(&editor, {
                let id = id.clone();
                move |this, editor, event: &InputEvent, cx| match event {
                    InputEvent::Change => this.text_changed(&id, &editor, cx),
                    InputEvent::Blur => this.autosave.flush_soon(),
                    InputEvent::PressEnter { .. } | InputEvent::Focus => {}
                }
            }),
            // Also told when only the cursor or the scrolling changed.
            cx.observe(&editor, move |this, editor, cx| {
                this.position_changed(&id, &editor, cx)
            }),
        ];
        let tab = &mut self.tabs[ix];
        tab.title = title;
        tab.empty = empty;
        tab.content = Content::Open {
            editor,
            _subscriptions: subscriptions,
        };
    }

    fn text_changed(&mut self, id: &NoteId, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|tab| tab.id == *id) else {
            return;
        };
        let tab = &mut self.tabs[ix];
        let text = editor.read(cx).text().clone();
        let title = notes::title(text.iter_lines().map(|line| line.to_string()));
        let retitled = tab.title != title;
        tab.title = title;
        // A text with a title is not empty; only without one is it looked
        // through.
        tab.empty = tab.title.is_none() && notes::is_empty(&text.to_string());
        self.autosave.edit(id.clone(), move || text.to_string());
        if retitled && ix == self.active {
            // The tab has grown, or shrunk.
            self.show_active_tab();
        }
        self.session_changed();
        cx.notify();
    }

    fn position_changed(
        &mut self,
        id: &NoteId,
        editor: &Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        let state = editor.read(cx);
        let range = state.selected_range();
        let position = Position {
            selection: (range.start, range.end),
            reversed: state.is_selection_reversed(),
            scroll: state.scroll_y_f64(),
        };
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == *id)
            && tab.position != position
        {
            tab.position = position;
            self.session_changed();
            cx.notify();
        }
    }

    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.push(self.blank_tab());
        self.activate(self.tabs.len() - 1, window, cx);
    }

    /// Opens a note, or shows its tab if it is open.
    pub fn open_note(&mut self, id: &NoteId, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.tabs.iter().position(|tab| tab.id == *id);
        let ix = ix.unwrap_or_else(|| {
            self.tabs.push(NoteTab::new(id.clone()));
            self.tabs.len() - 1
        });
        self.activate(ix, window, cx);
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
        let id = tab.id.clone();
        self.write_everything();
        if self.save_failures.contains_key(&id) {
            self.activate(ix, window, cx);
            return;
        }
        let tab = self.remove_tab(ix, window, cx);
        if !tab.empty {
            self.closed.push((ix, tab.to_session()));
        }
        self.autosave.closed(id);
    }

    /// Takes a tab away and shows the one that takes its place.
    fn remove_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> NoteTab {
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
            self.session_changed();
            cx.notify();
        }
        tab
    }

    fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some((ix, tab)) = self.closed.pop() {
            if self.tabs.iter().any(|open| open.id == tab.note) {
                continue;
            }
            // It may have been deleted since.
            if !self.notes.path(&tab.note).exists() {
                continue;
            }
            let ix = ix.min(self.tabs.len());
            self.tabs.insert(ix, NoteTab::restored(tab));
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
        let active = self.active_tab().id.clone();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.id == active)
            .unwrap_or(0);
        self.session_changed();
        cx.notify();
    }

    // Deleting

    /// Asks, and then moves the note to the Trash.
    pub fn ask_to_delete(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.tabs.iter().position(|tab| tab.id == id);
        // There is nothing in it to ask about.
        if let Some(ix) = open.filter(|ix| self.tabs[*ix].empty) {
            self.close_tab(ix, window, cx);
            return;
        }
        let title = match open {
            Some(ix) => self.tabs[ix].display_title(),
            None => display_title(self.summary(&id).and_then(|note| note.title.as_deref())),
        };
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
                    let _ = this.update(cx, |this, cx| this.delete(&id, window, cx));
                    true
                })
        });
    }

    fn delete(&mut self, id: &NoteId, window: &mut Window, cx: &mut Context<Self>) {
        // The keys of the list go on with the note after it.
        if self.list_selection.as_ref() == Some(id) {
            let shown = self.shown_notes();
            let ix = shown.iter().position(|note| note.id == *id).unwrap_or(0);
            let next = shown.get(ix + 1).or(ix.checked_sub(1).map(|ix| &shown[ix]));
            self.list_selection = next.map(|note| note.id.clone());
        }
        // Its latest text goes to the Trash with it.
        self.autosave.delete(id.clone());
        if let Some(ix) = self.tabs.iter().position(|tab| tab.id == *id) {
            let in_list = self.list_focus.is_focused(window);
            self.remove_tab(ix, window, cx);
            if in_list {
                self.list_focus.focus(window, cx);
            }
        }
        self.closed.retain(|(_, tab)| tab.note != *id);
        self.save_failures.remove(id);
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
                self.save_failures.remove(&summary.id);
                let list = self.list.get_or_insert_default();
                list.retain(|note| note.id != summary.id);
                let ix = list.partition_point(|note| note.edited > summary.edited);
                list.insert(ix, summary);
            }
            Event::SaveFailed(id, error) => {
                self.save_failures.insert(id, error.reason().into());
            }
            Event::Removed(id) => {
                if let Some(list) = &mut self.list {
                    list.retain(|note| note.id != id);
                }
            }
            Event::DeleteFailed(_, error) => {
                let message = format!("{} {}", t!("status.delete_failed"), error.reason());
                let note = Notification::new()
                    .message(message)
                    .with_type(NotificationType::Error);
                window.push_notification(note, cx);
            }
        }
        cx.notify();
    }

    /// Waits until everything is on disk, or known not to be.
    fn write_everything(&mut self) {
        let failures = self.autosave.flush().into_iter();
        self.save_failures = failures
            .map(|(id, error)| (id, error.reason().into()))
            .collect();
    }

    fn session_changed(&self) {
        self.autosave.session(Session {
            window: self.frame.clone(),
            sidebar: self.sidebar,
            tabs: self.tabs.iter().map(NoteTab::to_session).collect(),
            active: self.active,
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
        if self.sidebar.hidden && self.list_focus.is_focused(window) {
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

    fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.hidden = false;
        let shown = self.shown_notes();
        let active = &self.active_tab().id;
        let selected = shown
            .iter()
            .find(|note| note.id == *active)
            .or(shown.first());
        self.list_selection = selected.map(|note| note.id.clone());
        self.list_focus.focus(window, cx);
        self.session_changed();
        cx.notify();
    }

    fn move_in_list(&mut self, down: bool, cx: &mut Context<Self>) {
        let shown = self.shown_notes();
        let at = shown
            .iter()
            .position(|note| Some(&note.id) == self.list_selection.as_ref());
        let next = match (at, down) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(shown.len().saturating_sub(1)),
            (Some(at), false) => at.saturating_sub(1),
        };
        self.list_selection = shown.get(next).map(|note| note.id.clone());
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeChoice, window: &mut Window, cx: &mut Context<Self>) {
        self.theme = theme;
        theme::apply(theme, cx);
        set_menus(theme, cx);
        // The colours have changed either way; only the choice is not kept.
        if let Err(error) = config::save_theme(&self.config_path, theme) {
            let note = Notification::new()
                .message(error.to_string())
                .with_type(NotificationType::Error);
            window.push_notification(note, cx);
        }
        cx.notify();
    }

    fn render_text(&self, cx: &Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        // The first tab runs down into the corner, so it is round only when
        // another tab is in front.
        let round = !self.sidebar.hidden && self.active > 0;
        let area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .bg(color(Role::Surface))
            .when(round, |area| area.rounded_tl(px(10.)));
        match &tab.content {
            Content::Open { editor, .. } => area
                .pt(px(10.))
                .child(
                    Editor::new(editor)
                        .h_full()
                        .bordered(false)
                        .font_family(CODE_FONT)
                        .text_size(px(CODE_SIZE))
                        .line_height(px(22.))
                        .gutter_style(GutterStyle::default().with_gap(px(16.)))
                        // The component's own menu also has entries for code.
                        .context_menu(|menu, _, _| {
                            menu.menu(t!("menu.cut"), Box::new(Cut))
                                .menu(t!("menu.copy"), Box::new(Copy))
                                .menu(t!("menu.paste"), Box::new(Paste))
                                .separator()
                                .menu(t!("menu.select_all"), Box::new(SelectAll))
                        })
                        .aria_label(tab.display_title()),
                )
                .when(editor.read(cx).text().len() == 0, |area| {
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
                }),
            Content::Unreadable(reason) => area.child(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(t!("note.unreadable").into_owned())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(color(Role::TextMuted))
                            .child(reason.clone()),
                    ),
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
        h_flex()
            .id("app")
            .track_focus(&self.focus)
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
            .on_action(cx.listener(|this, _: &DeleteNote, window, cx| {
                this.ask_to_delete(this.active_tab().id.clone(), window, cx)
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
                if let Some(id) = this.list_selection.clone() {
                    this.open_note(&id, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ListDelete, window, cx| {
                if let Some(id) = this.list_selection.clone() {
                    this.ask_to_delete(id, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ListLeave, window, cx| this.focus_text(window, cx)))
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
                    .child(self.render_tabs(cx))
                    .child(self.render_text(cx))
                    .child(self.render_status(cx)),
            )
    }
}
