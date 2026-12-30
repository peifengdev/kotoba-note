//! The rendered Markdown: when it follows the text, where it is scrolled to,
//! and what a click in it does.

use std::ops::Range;
use std::sync::Once;
use std::time::Duration;

use gpui_kit::base::text::{MarkdownExtensions, TextView, TextViewState};
use gpui_kit::component::input::{EditorState, Rope, RopeExt as _};
use gpui_kit::prelude::*;
use gpui_kit::{
    Action, AnyElement, App, ClickEvent, Context, Entity, ImageSource, ListOffset, ListState,
    MouseButton, Pixels, Resource, Role as Accessible, ScrollEvent, SharedString, Task, Window,
    div, px,
};
use kotoba_note_core::Item;
use kotoba_note_core::disk::LineMap;
use kotoba_note_core::links::{self, Base, Link, Refusal};
use kotoba_note_core::markdown::{Outline, TaskBox, task_on_line};
use kotoba_note_core::session::ViewMode;
use rust_i18n::t;

use crate::commands::PREVIEW_CONTEXT;
use crate::documents::notify;
use crate::tab::{Kind, Tab};
use crate::theme::{self, Role, UI_FONT, color, line_height};
use crate::view::AppView;

/// Up to this many lines the preview follows while keys are being typed.
const LIVE_LINES: usize = 2_500;
/// The least time between two updates of such a text.
const LIVE_PAUSE: Duration = Duration::from_millis(150);
/// How long the keys must rest before a longer text is shown again.
const LONG_PAUSE: Duration = Duration::from_millis(400);
/// A longer text has no preview: it would take over 1 GB and stop the window.
const LONGEST: usize = 1024 * 1024;
/// A text up to this length is read at once, so that it is in the first frame.
/// The component library has the same limit.
const READ_AT_ONCE: usize = 4 * 1024;

const COLUMN: f32 = 680.;
/// How far an arrow key scrolls.
const STEP: f32 = 48.;

/// The rendered text of a tab.
pub struct Preview {
    pub view: Entity<TextViewState>,
    /// The text the view was given last, and which one of the tab it was.
    text: Rope,
    version: u64,
    /// Of the text the view shows.
    outline: Outline,
    /// Of a text the view was given and does not show yet.
    next: Option<Next>,
    update: Option<Task<()>>,
    too_long: bool,
    /// The place to go to as soon as it can be measured.
    destination: Option<Destination>,
    /// Where both sides were after the last frame. A side that is somewhere
    /// else in the next one was scrolled, and the other follows it.
    settled: Option<Settled>,
    /// The scroll position after the last frame.
    top: ListOffset,
}

struct Next {
    outline: Outline,
    /// Where the lines of the text before went.
    lines: LineMap,
}

enum Destination {
    Line(f64),
    Heading(SharedString),
}

#[derive(Clone, Copy, PartialEq)]
struct Settled {
    editor: f64,
    preview: ListOffset,
}

impl Preview {
    fn new(cx: &mut App) -> Self {
        register_font(cx);
        Self {
            view: cx.new(|cx| {
                TextViewState::markdown("", cx)
                    .scrollable(true)
                    .selectable(true)
            }),
            text: Rope::new(),
            version: 0,
            outline: Outline::default(),
            next: None,
            update: None,
            too_long: false,
            destination: None,
            settled: None,
            top: ListOffset::default(),
        }
    }

    fn list(&self, cx: &App) -> ListState {
        self.view.read(cx).list_state().clone()
    }

    fn show(&mut self, text: Rope, version: u64, whole: &str, next: Next, cx: &mut App) {
        self.text = text;
        self.version = version;
        self.next = Some(next);
        self.view.update(cx, |view, cx| view.set_text(whole, cx));
    }

    /// Scrolls so that a line of the source is at the top, or this far below
    /// it. Says no while the block it is in has not been measured.
    fn scroll_to(&self, line: f64, below: Pixels, list: &ListState) -> bool {
        let Some((block, part)) = self.outline.place(line) else {
            return true;
        };
        list.scroll_to(ListOffset {
            item_ix: block,
            offset_in_item: px(0.),
        });
        match list.bounds_for_item(block) {
            Some(bounds) => {
                list.scroll_by(bounds.size.height * part as f32 - below);
                true
            }
            None => false,
        }
    }

    /// The line of the source this far below the top.
    fn line_at(&self, below: Pixels, list: &ListState) -> f64 {
        let y = list.viewport_bounds().top() + below;
        let mut block = list.logical_scroll_top().item_ix;
        while let Some(bounds) = list.bounds_for_item(block) {
            if y < bounds.bottom() {
                let part = (y - bounds.top()) / bounds.size.height;
                return self.outline.line(block, part.into());
            }
            block += 1;
        }
        self.outline.line(block, 0.)
    }
}

/// How far a side is scrolled, from 0 to 1.
fn progress(list: &ListState) -> f32 {
    let most = list.max_offset_for_scrollbar().y;
    if most <= px(0.) {
        return 0.;
    }
    (-list.scroll_px_offset_for_scrollbar().y / most).clamp(0., 1.)
}

fn editor_height(editor: &EditorState) -> f64 {
    editor.input_bounds().size.height.into()
}

/// At its end the last line is at the bottom. The editor can be scrolled
/// further than that.
fn editor_progress(editor: &EditorState) -> f64 {
    let rows = editor.display_map().display_row_count() as f64;
    let most = rows * f64::from(line_height()) - editor_height(editor);
    if most <= 0. {
        return 0.;
    }
    (-editor.scroll_y_f64() / most).clamp(0., 1.)
}

/// The line this far below the start of the text, wrapped lines counted.
fn editor_line(editor: &EditorState, y: f64) -> f64 {
    let map = editor.display_map();
    let row = (y / f64::from(line_height())).max(0.);
    let last = map.display_row_count().saturating_sub(1);
    let line = map.display_row_to_buffer_line((row as usize).min(last));
    match map.buffer_line_to_display_row_range(line) {
        Some(rows) => {
            let part = (row - rows.start as f64) / rows.len() as f64;
            line as f64 + part.clamp(0., 1.)
        }
        None => line as f64,
    }
}

/// The opposite of [`editor_line`].
fn editor_y(editor: &EditorState, line: f64) -> f64 {
    let map = editor.display_map();
    let last = map.buffer_line_count().saturating_sub(1);
    let whole = (line.max(0.) as usize).min(last);
    let row = match map.buffer_line_to_display_row_range(whole) {
        Some(rows) => rows.start as f64 + (line - whole as f64).clamp(0., 1.) * rows.len() as f64,
        None => 0.,
    };
    row * f64::from(line_height())
}

pub fn lines_in_sight(editor: &EditorState) -> Range<usize> {
    let top = -editor.scroll_y_f64();
    let bottom = top + editor_height(editor);
    editor_line(editor, top) as usize..editor_line(editor, bottom) as usize + 1
}

/// Scrolls to a line that is out of sight.
pub fn reveal_line(editor: &mut EditorState, line: usize, cx: &mut Context<EditorState>) {
    let (y, height) = (editor_y(editor, line as f64), editor_height(editor));
    let top = -editor.scroll_y_f64();
    if y < top || y + f64::from(line_height()) > top + height {
        editor.set_scroll_y_f64(-(y - height / 3.).max(0.), cx);
    }
}

/// The headings' font. Done when the first preview opens: a launch without one
/// does not wait for it.
fn register_font(cx: &App) {
    static DONE: Once = Once::new();
    DONE.call_once(|| {
        let font = include_bytes!("../fonts/ZenMaruGothic-Bold.ttf");
        // Without it the headings are in the system font.
        let _ = cx.text_system().add_fonts(vec![font.as_slice().into()]);
    });
}

impl AppView {
    // The view of a tab

    /// ⌘E: from the preview to the text, and from the text to the preview. A
    /// text without a preview goes between editing and reading.
    pub fn toggle_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active_tab();
        let mode = match tab.mode() {
            ViewMode::Preview => ViewMode::Edit,
            ViewMode::Edit if tab.is_read_only() => ViewMode::Edit,
            ViewMode::Edit | ViewMode::Split => ViewMode::Preview,
        };
        self.set_mode(mode, window, cx);
    }

    /// ⌘\: both beside each other, or the text alone again.
    pub fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = match self.active_tab().mode() {
            ViewMode::Split => ViewMode::Edit,
            ViewMode::Edit | ViewMode::Preview => ViewMode::Split,
        };
        self.set_mode(mode, window, cx);
    }

    /// Shows the tab in another way, at the same place in the text.
    pub fn set_mode(&mut self, mode: ViewMode, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        if tab.kind() == Kind::Text {
            return self.set_read_only(mode == ViewMode::Preview, window, cx);
        }
        let before = tab.mode();
        if before == mode {
            return;
        }
        let line = match (before, mode, &tab.preview, tab.editor()) {
            (ViewMode::Preview, ..) => tab.reading,
            (ViewMode::Split, ViewMode::Preview, Some(preview), _) => {
                Some(preview.line_at(px(0.), &preview.list(cx)))
            }
            (_, _, _, Some(editor)) => {
                let editor = editor.read(cx);
                Some(editor_line(editor, -editor.scroll_y_f64()))
            }
            _ => None,
        };
        let tab = &mut self.tabs[self.active];
        tab.mode = mode;
        tab.reading = line.filter(|_| mode == ViewMode::Preview);
        if let Some(preview) = &mut tab.preview {
            preview.settled = None;
        }
        self.show_preview(cx);
        if mode != ViewMode::Preview
            && let Some(line) = line
        {
            self.scroll_editor(line, window, cx);
        }
        self.focus_text(window, cx);
        self.session_changed();
        cx.notify();
    }

    /// Shows a text without a preview for reading only, or for editing again.
    fn set_read_only(&mut self, read_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        if tab.is_unreadable() || tab.is_read_only() == read_only {
            return;
        }
        tab.mode = match read_only {
            true => ViewMode::Preview,
            false => ViewMode::Edit,
        };
        self.focus_text(window, cx);
        self.session_changed();
        cx.notify();
    }

    /// Gives the tab in front its preview, if it shows one, and brings it up
    /// to date.
    pub fn show_preview(&mut self, cx: &mut Context<Self>) {
        let ix = self.active;
        let tab = &mut self.tabs[ix];
        if tab.mode() == ViewMode::Edit || tab.is_unreadable() {
            return;
        }
        let reading = tab.reading.map(Destination::Line);
        let is_new = tab.preview.is_none();
        let preview = tab.preview.get_or_insert_with(|| Preview::new(cx));
        if preview.settled.is_none() && preview.destination.is_none() {
            preview.destination = reading;
        }
        if is_new || preview.version != tab.version {
            self.update_preview(ix, Duration::ZERO, cx);
        }
    }

    /// The text of a tab has changed.
    pub fn preview_changed(&mut self, ix: usize, cx: &mut Context<Self>) {
        let tab = &self.tabs[ix];
        let (Some(preview), Some(text)) = (&tab.preview, tab.text(cx)) else {
            return;
        };
        if ix != self.active || tab.mode() == ViewMode::Edit {
            return;
        }
        if text.lines_len() > LIVE_LINES {
            self.update_preview(ix, LONG_PAUSE, cx);
        } else if preview.update.is_none() {
            self.update_preview(ix, LIVE_PAUSE, cx);
        }
    }

    /// Shows the text of a tab in its preview after a pause. This takes the
    /// place of an update that is waiting.
    fn update_preview(&mut self, ix: usize, pause: Duration, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[ix];
        let (version, text) = (tab.version, tab.text(cx));
        let (Some(preview), Some(text)) = (&mut tab.preview, text) else {
            return;
        };
        preview.too_long = text.len() > LONGEST;
        if preview.too_long {
            preview.update = None;
            preview.outline = Outline::default();
            preview.text = Rope::new();
            preview.version = version;
            preview.view.update(cx, |view, cx| view.set_text("", cx));
            return;
        }
        if pause.is_zero() && text.len() <= READ_AT_ONCE {
            let (whole, next) = read(&preview.text, &text);
            preview.update = None;
            preview.show(text, version, &whole, next, cx);
            cx.notify();
            return;
        }
        let view = preview.view.clone();
        preview.update = Some(cx.spawn(async move |this, cx| {
            if !pause.is_zero() {
                cx.background_executor().timer(pause).await;
            }
            let find = |this: &AppView| {
                let mut tabs = this.tabs.iter();
                tabs.position(|tab| tab.preview.as_ref().is_some_and(|own| own.view == view))
            };
            let Ok(Some((old, text, version))) = this.update(cx, |this, cx| {
                let tab = &this.tabs[find(this)?];
                let old = tab.preview.as_ref()?.text.clone();
                Some((old, tab.text(cx)?, tab.version))
            }) else {
                return;
            };
            let given = text.clone();
            let (whole, next) = cx.background_spawn(async move { read(&old, &text) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(ix) = find(this) else {
                    return;
                };
                let tab = &mut this.tabs[ix];
                let is_old = tab.version != version;
                if let Some(preview) = &mut tab.preview {
                    preview.update = None;
                    preview.show(given, version, &whole, next, cx);
                }
                if is_old {
                    // Something was typed in between.
                    this.preview_changed(ix, cx);
                }
                cx.notify();
            });
        }));
    }

    // Scrolling

    /// Puts a line at the top of the editor.
    fn scroll_editor(&self, line: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_editor_to(move |editor| editor_y(editor, line), window, cx);
    }

    /// Brings a line into the upper part of the editor, with what is before
    /// it in view.
    pub fn show_line(&self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let place = move |editor: &EditorState| {
            (editor_y(editor, line as f64) - editor_height(editor) / 3.).max(0.)
        };
        self.scroll_editor_to(place, window, cx);
    }

    fn scroll_editor_to(
        &self,
        place: impl Fn(&EditorState) -> f64 + Copy + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_tab().editor().cloned() else {
            return;
        };
        let scroll = move |editor: &mut EditorState, cx: &mut Context<EditorState>| {
            let y = place(editor);
            if editor.scroll_y_f64() != -y {
                editor.set_scroll_y_f64(-y, cx);
            }
        };
        editor.update(cx, scroll);
        // Its lines may be wrapped in another way once it has its new width.
        window.on_next_frame(move |_, cx| editor.update(cx, scroll));
    }

    /// Before a frame is laid out: brings the preview, or the editor beside
    /// it, to its place.
    fn place_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        let mode = tab.mode();
        let editor = tab.editor().cloned();
        let Some(preview) = &mut tab.preview else {
            return;
        };
        let list = preview.list(cx);
        let mut again = false;
        if !preview.view.read(cx).is_parsing()
            && let Some(next) = preview.next.take()
        {
            // The view goes back to its start when the number of blocks is
            // another one. What was at the top comes back there.
            let line = preview.outline.line(preview.top.item_ix, 0.);
            let is_first = preview.outline.is_empty();
            preview.outline = next.outline;
            if !is_first {
                if let Some(reading) = &mut tab.reading {
                    let line = next.lines.line(*reading as usize);
                    *reading = line as f64 + reading.fract();
                }
                let line = next.lines.line(line as usize);
                if let Some((block, _)) = preview.outline.place(line as f64) {
                    list.scroll_to(ListOffset {
                        item_ix: block,
                        offset_in_item: preview.top.offset_in_item,
                    });
                }
                if let Some(settled) = &mut preview.settled {
                    settled.preview = list.logical_scroll_top();
                }
            }
            // The blocks are measured in this frame.
            window.request_animation_frame();
            return;
        }
        if preview.outline.is_empty() {
            return;
        }
        if let Some(destination) = &preview.destination {
            let line = match destination {
                Destination::Line(line) => Some(*line),
                Destination::Heading(name) => preview.outline.heading(name).map(|at| at as f64),
            };
            match line {
                Some(line) if !preview.scroll_to(line, px(0.), &list) => again = true,
                Some(line) => {
                    let is_heading = matches!(destination, Destination::Heading(_));
                    preview.destination = None;
                    if is_heading && mode == ViewMode::Preview {
                        tab.reading = Some(line);
                    }
                }
                None => {
                    preview.destination = None;
                    explain_refusal(t!("link.no_heading"), window, cx);
                }
            }
        }
        let tab = &mut self.tabs[self.active];
        if !again
            && mode == ViewMode::Split
            && let (Some(preview), Some(editor)) = (&mut tab.preview, editor)
        {
            again = follow(preview, &editor, &list, cx);
        }
        if again {
            window.request_animation_frame();
        }
    }

    /// After a frame was laid out: remembers where both sides are.
    fn preview_placed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        let mode = tab.mode();
        let scroll = tab
            .editor()
            .map_or(0., |editor| editor.read(cx).scroll_y_f64());
        let Some(preview) = &mut tab.preview else {
            return;
        };
        let list = preview.list(cx);
        let top = list.logical_scroll_top();
        preview.top = top;
        if preview.outline.is_empty() || preview.next.is_some() || preview.destination.is_some() {
            return;
        }
        let was_scrolled = preview
            .settled
            .is_some_and(|settled| settled.preview != top);
        match (mode, &mut preview.settled) {
            // The editor moves in its own layout to keep the cursor in view.
            // The preview follows in the next frame.
            (ViewMode::Split, Some(settled)) => {
                settled.preview = top;
                if settled.editor != scroll {
                    window.request_animation_frame();
                }
            }
            (ViewMode::Split, None) => window.request_animation_frame(),
            (_, settled) => {
                *settled = Some(Settled {
                    editor: scroll,
                    preview: top,
                });
            }
        }
        if mode == ViewMode::Preview && was_scrolled {
            tab.reading = Some(preview.line_at(px(0.), &list));
            self.session_changed();
        }
    }

    pub fn scroll_preview(&mut self, scroll: PreviewScroll, cx: &mut Context<Self>) {
        let Some(preview) = &self.active_tab().preview else {
            return;
        };
        let list = preview.list(cx);
        // A line of the page before stays in view.
        let page = list.viewport_bounds().size.height - px(STEP);
        match scroll {
            PreviewScroll::Lines(count) => list.scroll_by(px(STEP) * count),
            PreviewScroll::Pages(count) => list.scroll_by(page * count),
            PreviewScroll::Start => list.scroll_to(ListOffset::default()),
            PreviewScroll::End => list.scroll_to_end(),
        }
        cx.notify();
    }

    // Tasks

    /// A click on a task box in the preview, given the place of the box with
    /// its brackets.
    pub fn toggle_shown_task(
        &mut self,
        marker: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.active_tab();
        // What was typed since moves the places in the text.
        let is_current = tab
            .preview
            .as_ref()
            .is_some_and(|preview| preview.version == tab.version && preview.next.is_none());
        if !is_current {
            return;
        }
        let mark = marker.start + 1..marker.end - 1;
        let Some(text) = tab.text(cx) else {
            return;
        };
        let checked = text.slice(mark.clone()).chars().any(|mark| mark != ' ');
        let task = TaskBox { mark, checked };
        self.toggle(&task, window, cx);
        if tab_in_split(self.active_tab()) {
            self.focus_text(window, cx);
        }
    }

    /// ⌘L: the task on the line of the cursor.
    pub fn toggle_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_tab().editor() else {
            return;
        };
        let editor = editor.read(cx);
        let line = editor.cursor_position().line as usize;
        let text = editor.text();
        let lines = text.iter_lines().map(|line| line.to_string());
        let Some(mut task) = task_on_line(lines, line) else {
            return;
        };
        let start = text.line_start_offset(line);
        task.mark = start + task.mark.start..start + task.mark.end;
        self.toggle(&task, window, cx);
    }

    /// Changes one character, as one step to undo, and leaves the cursor.
    fn toggle(&mut self, task: &TaskBox, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.active;
        let Some(editor) = self.tabs[ix].editor().cloned() else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let (selections, scroll) = (editor.selections(), editor.scroll_y_f64());
            editor.begin_undo_group();
            editor.set_selected_range(task.mark.clone(), cx);
            editor.replace(task.toggled(), window, cx);
            editor.set_selections(selections, cx);
            editor.end_undo_group();
            editor.set_scroll_y_f64(scroll, cx);
        });
        // The box changes at once, however long the text is.
        self.update_preview(ix, Duration::ZERO, cx);
    }

    /// Hands a command to the editor when the preview has the focus.
    pub fn pass_to_editor(
        &mut self,
        action: Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_tab().editor().cloned() else {
            return;
        };
        // It comes back here when the editor has nothing to do.
        if self.editor_is_behind {
            return;
        }
        // Only what is in the window takes commands, so the editor is drawn
        // behind the preview for one frame. The first callback comes before
        // that frame and the second after it.
        self.editor_is_behind = true;
        cx.notify();
        let this = cx.weak_entity();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let handle = gpui_kit::Focusable::focus_handle(&editor, cx);
                handle.dispatch_action(action.as_ref(), window, cx);
                let _ = this.update(cx, |this, cx| {
                    this.editor_is_behind = false;
                    if this.active_tab().mode() != ViewMode::Edit {
                        this.update_preview(this.active, Duration::ZERO, cx);
                    }
                    cx.notify();
                });
            });
        });
    }

    // Links and images

    /// Where the paths in the text of a tab start.
    fn base_of(&self, tab: &Tab) -> Option<Base> {
        let folder = tab.item.file()?.parent()?.to_path_buf();
        let root = match self.place_of(tab.item.file()?) {
            Some(place) => place.root,
            None => folder.clone(),
        };
        Some(Base { folder, root })
    }

    pub fn follow_link(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.active_tab().mode();
        let base = self.base_of(self.active_tab());
        let heading = match links::resolve(address, base.as_ref()) {
            Ok(Link::Web(address)) => return cx.open_url(&address),
            Ok(Link::Heading(heading)) => Some(heading),
            Ok(Link::File { path, heading }) => {
                self.open_file(&path, window, cx);
                // Whoever reads goes on reading.
                self.set_mode(mode, window, cx);
                heading
            }
            Err(reason) => {
                let reason = match reason {
                    Refusal::Scheme => t!("link.scheme"),
                    Refusal::NoFolder => t!("link.no_folder"),
                    Refusal::Outside => t!("link.outside"),
                    Refusal::Missing => t!("link.missing"),
                    Refusal::Folder => t!("file.directory"),
                };
                return explain_refusal(format!("{reason} {address}"), window, cx);
            }
        };
        match heading.as_deref() {
            None => {}
            Some("") => self.scroll_preview(PreviewScroll::Start, cx),
            Some(heading) => {
                if let Some(preview) = &mut self.tabs[self.active].preview {
                    preview.destination = Some(Destination::Heading(heading.to_owned().into()));
                    cx.notify();
                }
            }
        }
    }

    // Drawing

    /// The preview of the tab in front, this wide.
    pub fn render_preview(&self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab();
        let Some(preview) = &tab.preview else {
            return div().into_any_element();
        };
        if preview.too_long {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.))
                .text_center()
                .child(t!("preview.too_long").into_owned())
                .into_any_element();
        }
        let split = tab_in_split(tab);
        let margin = if split { 32. } else { 48. };
        // Narrow windows need the room for the text.
        let margin = px(margin).min(width * 0.08);
        let margin = margin.max((width - px(COLUMN)) * 0.5);
        let app = cx.weak_entity();
        let base = self.base_of(tab);
        let list = preview.list(cx);
        let view = TextView::new(&preview.view)
            .scrollable(true)
            .selectable(true)
            .style(theme::preview_style(split))
            .markdown_extensions(MarkdownExtensions::default().frontmatter())
            // Takes away the name of the language, which would lie over the
            // first line of the code.
            .code_block_actions(|_, _, _| div())
            .image_source(move |address| image_source(address, base.as_ref()))
            .on_link_click({
                let app = app.clone();
                move |address, event, window, cx| {
                    let is_open = match event {
                        ClickEvent::Mouse(click) => {
                            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
                        }
                        ClickEvent::Keyboard(_) => true,
                        ClickEvent::Touch(click) => !click.long_press,
                    };
                    if is_open {
                        let address = address.clone();
                        let _ = app.update(cx, |app, cx| app.follow_link(&address, window, cx));
                    }
                }
            })
            .on_task_toggle(move |event, window, cx| {
                let _ = app.update(cx, |app, cx| {
                    app.toggle_shown_task(event.marker_range(), window, cx)
                });
            })
            .px(margin)
            .py(px(12.));
        div()
            .id("preview")
            .role(Accessible::Group)
            .aria_label(t!("preview.preview"))
            .key_context(PREVIEW_CONTEXT)
            .size_full()
            .bg(color(Role::Surface))
            .font_family(UI_FONT)
            .text_size(px(theme::PREVIEW_SIZE))
            .line_height(gpui_kit::relative(1.75))
            .text_color(color(Role::Text))
            // The margins scroll the text like the text itself.
            .on_scroll(cx.listener(move |_, event: &ScrollEvent, window, cx| {
                if !list.viewport_bounds().contains(&event.position) {
                    list.scroll_by(-event.delta.pixel_delta(window.line_height()).y);
                    cx.notify();
                }
            }))
            .child(view)
            .into_any_element()
    }

    /// Goes before the editor and the preview, so that it is first to know
    /// when a frame is laid out.
    pub fn render_placement(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (before, after) = (cx.weak_entity(), cx.weak_entity());
        gpui_kit::canvas(
            move |_, window, cx| {
                let _ = before.update(cx, |app, cx| app.place_preview(window, cx));
            },
            move |_, _, window, cx| {
                let _ = after.update(cx, |app, cx| app.preview_placed(window, cx));
            },
        )
        .absolute()
        .size_0()
    }
}

/// How far a key scrolls the preview.
pub enum PreviewScroll {
    Lines(f32),
    Pages(f32),
    Start,
    End,
}

/// Lets the side that was not scrolled follow the other. The same line of the
/// source is at the same height on both: at the top when they are at their
/// start, at the bottom when they are at their end. Says whether to try again
/// in the next frame.
fn follow(
    preview: &mut Preview,
    editor: &Entity<EditorState>,
    list: &ListState,
    cx: &mut App,
) -> bool {
    let state = editor.read(cx);
    let scroll = state.scroll_y_f64();
    let top = list.logical_scroll_top();
    let by_preview = match preview.settled {
        Some(settled) if settled.editor != scroll => false,
        Some(settled) if settled.preview != top => true,
        Some(_) => return false,
        None => false,
    };
    if by_preview {
        let part = progress(list);
        let line = preview.line_at(list.viewport_bounds().size.height * part, list);
        let most = (state.content_height_f64() - editor_height(state)).max(0.);
        let y = editor_y(state, line) - editor_height(state) * f64::from(part);
        let scroll = -y.clamp(0., most);
        editor.update(cx, |editor, cx| editor.set_scroll_y_f64(scroll, cx));
        preview.settled = Some(Settled {
            editor: scroll,
            preview: top,
        });
        return false;
    }
    let part = editor_progress(state);
    let line = editor_line(state, editor_height(state) * part - scroll);
    let below = list.viewport_bounds().size.height * part as f32;
    if part >= 1. {
        // Footnotes are at the end, wherever they are in the source.
        list.scroll_to_end();
    } else if !preview.scroll_to(line, below, list) {
        return true;
    }
    preview.settled = Some(Settled {
        editor: scroll,
        preview: list.logical_scroll_top(),
    });
    false
}

fn tab_in_split(tab: &Tab) -> bool {
    tab.mode() == ViewMode::Split
}

fn read(old: &Rope, new: &Rope) -> (String, Next) {
    let whole = new.to_string();
    let next = Next {
        outline: Outline::of(&whole),
        lines: LineMap::new(&old.to_string(), &whole),
    };
    (whole, next)
}

fn image_source(address: &str, base: Option<&Base>) -> ImageSource {
    ImageSource::Resource(match links::image(address, base) {
        Some(path) => Resource::Path(path.into()),
        // Found nowhere, so its description is shown. An address on the web is
        // never asked for.
        None => Resource::Embedded("".into()),
    })
}

fn explain_refusal(
    message: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    notify(message, window, cx);
}

/// Whether the text of a tab is Markdown.
pub fn is_markdown(item: &Item) -> bool {
    use crate::syntax;
    match item {
        Item::Note(_) => true,
        Item::File(path) => {
            syntax::language_of(&crate::tab::file_name(path)) == Some(syntax::MARKDOWN)
        }
    }
}
