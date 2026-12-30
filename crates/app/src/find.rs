//! ⌘F: the bar above the text that finds and replaces in it.

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    EditorState, Input, InputEvent, InputState, RopeExt as _, TextDecoration,
    TextDecorationCollection,
};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::{Disableable as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Focusable as _, HighlightStyle, Role as Accessible, Subscription, Task,
    Window, canvas, div, px,
};
use kotoba_note_core::find::{Query, first_from, last_before};
use rust_i18n::t;

use crate::commands::*;
use crate::icons::{IconName, icon};
use crate::preview::{lines_in_sight, reveal_line};
use crate::theme::{Role, color};
use crate::view::AppView;

/// How many lines are marked above and below the ones in sight. The editor
/// carries every mark through every edit, which a text full of them would feel.
const LINES_AROUND: usize = 200;

/// The bar and what it found in the tab in front. It is one for all tabs, and
/// looks in the next one for the same.
pub struct Find {
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    case_sensitive: bool,
    whole_word: bool,
    is_open: bool,
    places: Vec<Range<usize>>,
    current: usize,
    /// The lines whose places are marked.
    marked: Vec<Range<usize>>,
    /// Where to look from: the place found first is the next one after it.
    from: usize,
    /// The place it finds is to be shown.
    go: bool,
    searching: Option<Task<()>>,
    _typing: Subscription,
}

impl Find {
    fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        let typing = cx.subscribe(&query, |this: &mut AppView, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.find_again(true, cx);
            }
        });
        Self {
            query,
            replacement: cx.new(|cx| InputState::new(window, cx)),
            case_sensitive: false,
            whole_word: false,
            is_open: false,
            places: Vec::new(),
            current: 0,
            marked: Vec::new(),
            from: 0,
            go: false,
            searching: None,
            _typing: typing,
        }
    }

    fn query(&self, cx: &Context<AppView>) -> Query {
        Query {
            text: self.query.read(cx).value().to_string(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
        }
    }
}

impl AppView {
    /// The bar, while it is open.
    pub fn open_find_bar(&self) -> Option<&Find> {
        self.find.as_ref().filter(|find| find.is_open)
    }

    /// The editor in front and where what is found in it is marked.
    fn searched(&self) -> Option<(Entity<EditorState>, TextDecorationCollection)> {
        let tab = self.active_tab();
        Some((tab.editor()?.clone(), tab.marks()?.clone()))
    }

    /// ⌘F and ⌥⌘F: opens the bar, to look for the selected text if there is
    /// one, or else for the same as the last time.
    pub fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((editor, _)) = self.searched() else {
            return;
        };
        let can_replace = replace && !self.active_tab().is_read_only();
        let find = self.find.get_or_insert_with(|| Find::new(window, cx));
        find.is_open = true;
        let editor = editor.read(cx);
        find.from = editor.selected_range().start;
        let selected = editor.selected_value();
        let has_new_query = !selected.is_empty() && !selected.contains('\n');
        let is_known = find.query.read(cx).value() == selected;
        if has_new_query && !is_known {
            find.query
                .update(cx, |query, cx| query.set_value(selected, window, cx));
        }
        for field in [&find.query, &find.replacement] {
            field.update(cx, |field, cx| field.select_all(window, cx));
        }
        let field = match can_replace {
            true => &find.replacement,
            false => &find.query,
        };
        field.update(cx, |field, cx| field.focus(window, cx));
        self.name_find_fields(window, cx);
        // The mark of a place would be hidden by the selection.
        self.find_again(has_new_query, cx);
    }

    /// The names of the fields, in the language of the interface.
    pub fn name_find_fields(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            for (field, name) in [
                (&find.query, t!("find.label")),
                (&find.replacement, t!("find.replacement")),
            ] {
                field.update(cx, |field, cx| {
                    field.set_placeholder(name.into_owned(), window, cx)
                });
            }
        }
    }

    /// Closes the bar and goes on in the text, with the place that was found
    /// selected.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_find(cx);
        let Some(find) = &mut self.find else {
            return;
        };
        find.is_open = false;
        let place = find.places.get(find.current).cloned();
        find.places.clear();
        if let Some((editor, marks)) = self.searched() {
            marks.clear(cx);
            if let Some(place) = place
                && editor.read(cx).selected_range() == (place.end..place.end)
            {
                editor.update(cx, |editor, cx| editor.set_selected_range(place, cx));
            }
        }
        self.focus_text(window, cx);
        cx.notify();
    }

    /// Another tab is in front.
    pub fn find_in_tab(&mut self, cx: &mut Context<Self>) {
        if self.open_find_bar().is_none() {
            return;
        }
        for (ix, tab) in self.tabs.iter().enumerate() {
            if let Some(marks) = tab.marks()
                && ix != self.active
                && !marks.get_ranges(cx).is_empty()
            {
                marks.clear(cx);
            }
        }
        let start = self.active_tab().position.selection.0;
        if let Some(find) = &mut self.find {
            find.from = start;
        }
        self.find_again(false, cx);
    }

    /// The text in front has changed. The place it is at is the next one after
    /// the cursor, unless a replacement has set another.
    pub fn find_after_edit(&mut self, cx: &mut Context<Self>) {
        let Some((editor, _)) = self.searched() else {
            return;
        };
        let start = editor.read(cx).selected_range().start;
        if let Some(find) = self.find.as_mut().filter(|find| !find.go) {
            find.from = start;
        }
        self.find_again(false, cx);
    }

    /// Looks for the query in the text as it is now, in the background. With
    /// `go` the text scrolls to what it finds.
    pub fn find_again(&mut self, go: bool, cx: &mut Context<Self>) {
        let editor = self.active_tab().editor().cloned();
        let Some(find) = self.find.as_mut().filter(|find| find.is_open) else {
            return;
        };
        find.go |= go;
        let query = find.query(cx);
        let text = editor.map(|editor| editor.read(cx).text().clone());
        find.searching = Some(cx.spawn(async move |this, cx| {
            let search = async move {
                let text = text.map(|text| text.to_string());
                text.map_or_else(Vec::new, |text| query.find(&text))
            };
            let places = cx.background_spawn(search).await;
            let _ = this.update(cx, |this, cx| this.show_found(places, cx));
        }));
        cx.notify();
    }

    /// Finishes a search that is still going on, for a command that needs its
    /// result.
    fn settle_find(&mut self, cx: &mut Context<Self>) {
        if self
            .open_find_bar()
            .is_some_and(|find| find.searching.is_some())
        {
            self.find_now(cx);
        }
    }

    fn find_now(&mut self, cx: &mut Context<Self>) -> String {
        let text = self.active_tab().text(cx);
        let text = text.map_or_else(String::new, |text| text.to_string());
        let query = self.open_find_bar().map(|find| find.query(cx));
        let places = query.map_or_else(Vec::new, |query| query.find(&text));
        self.show_found(places, cx);
        text
    }

    fn show_found(&mut self, places: Vec<Range<usize>>, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        find.searching = None;
        find.current = first_from(&places, find.from);
        find.places = places;
        let go = std::mem::take(&mut find.go);
        self.mark_found(cx);
        if go {
            self.go_to_current(cx);
        }
        cx.notify();
    }

    /// Colours what was found near the lines in sight and near the cursor, and
    /// the place it is at in another way.
    pub fn mark_found(&mut self, cx: &mut Context<Self>) {
        let Some((editor, marks)) = self.searched() else {
            return;
        };
        let Some(find) = self.find.as_mut().filter(|find| find.is_open) else {
            return;
        };
        let style = |text: Role, ground: Role| HighlightStyle {
            color: Some(color(text).into()),
            background_color: Some(color(ground).into()),
            ..Default::default()
        };
        let current = style(Role::MatchCurrentText, Role::MatchCurrentGround);
        let other = style(Role::MatchText, Role::MatchGround);
        let editor = editor.read(cx);
        let mut lines = lines_to_see(editor).map(|lines| {
            lines.start.saturating_sub(LINES_AROUND)..lines.end.saturating_add(LINES_AROUND)
        });
        lines.sort_by_key(|lines| lines.start);
        let mut decorations = Vec::new();
        let mut done = 0;
        for lines in &lines {
            let start = editor.text().line_start_offset(lines.start);
            let end = editor.text().line_start_offset(lines.end);
            let first = find.places.partition_point(|place| place.end <= start);
            let last = find.places.partition_point(|place| place.start < end);
            for ix in first.max(done)..last {
                let style = if ix == find.current { current } else { other };
                decorations.push(TextDecoration::new(find.places[ix].clone(), style));
            }
            done = done.max(last);
        }
        find.marked = lines.to_vec();
        marks.set(decorations, cx);
    }

    /// The text has been drawn, maybe scrolled to where nothing is marked yet.
    fn mark_in_sight(&mut self, cx: &mut Context<Self>) {
        // A search that is going on marks what it finds.
        let Some(find) = self.open_find_bar().filter(|find| find.searching.is_none()) else {
            return;
        };
        let Some((editor, _)) = self.searched() else {
            return;
        };
        let is_marked = |lines: &Range<usize>| {
            let mut marked = find.marked.iter();
            marked.any(|marked| marked.start <= lines.start && lines.end <= marked.end)
        };
        if !lines_to_see(editor.read(cx)).iter().all(is_marked) {
            self.mark_found(cx);
        }
    }

    /// Puts the cursor at the end of the current place, where it hides
    /// nothing, and scrolls there.
    fn go_to_current(&mut self, cx: &mut Context<Self>) {
        let (Some(find), Some((editor, _))) = (self.open_find_bar(), self.searched()) else {
            return;
        };
        let Some(place) = find.places.get(find.current).cloned() else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let line = editor.text().offset_to_position(place.start).line;
            editor.set_selected_range(place.end..place.end, cx);
            reveal_line(editor, line as usize, cx);
        });
    }

    /// Goes to the next place after the cursor, or to the last one before it.
    pub fn find_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.settle_find(cx);
        let Some((editor, _)) = self.searched() else {
            return;
        };
        let selection = editor.read(cx).selected_range();
        let Some(find) = &mut self.find else {
            return;
        };
        find.current = match forward {
            true => first_from(&find.places, selection.end),
            false => last_before(&find.places, selection.end),
        };
        if let Some(place) = find.places.get(find.current) {
            find.from = place.start;
        }
        self.mark_found(cx);
        self.go_to_current(cx);
        cx.notify();
    }

    fn switch_find(&mut self, switch: impl FnOnce(&mut Find), cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find {
            switch(find);
            self.find_again(true, cx);
        }
    }

    pub fn switch_find_case(&mut self, cx: &mut Context<Self>) {
        self.switch_find(|find| find.case_sensitive = !find.case_sensitive, cx);
    }

    pub fn switch_find_word(&mut self, cx: &mut Context<Self>) {
        self.switch_find(|find| find.whole_word = !find.whole_word, cx);
    }

    pub fn switch_find_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let can_replace = !self.active_tab().is_read_only();
        if let Some(find) = self.open_find_bar().filter(|_| can_replace) {
            let in_query = find.query.read(cx).focus_handle(cx).is_focused(window);
            let field = match in_query {
                true => &find.replacement,
                false => &find.query,
            };
            field.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(window, cx);
            });
        }
    }

    /// Enter: the next place, or in the field for the replacement, replaces
    /// the one it is at.
    pub fn confirm_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let replaces = self.open_find_bar().is_some_and(|find| {
            let field = find.replacement.read(cx).focus_handle(cx);
            field.is_focused(window)
        });
        match replaces {
            true => self.replace_found(window, cx),
            false => self.find_next(true, cx),
        }
    }

    /// Replaces the place it is at and goes to the next one. Before that it
    /// goes there, so that nothing is replaced out of sight.
    pub fn replace_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab().is_read_only() {
            return;
        }
        // What was found may be about an older text.
        self.find_now(cx);
        let Some((editor, _)) = self.searched() else {
            return;
        };
        let Some(find) = self.find.as_mut().filter(|find| find.is_open) else {
            return;
        };
        let Some(place) = find.places.get(find.current).cloned() else {
            return;
        };
        if editor.read(cx).selected_range() != (place.end..place.end) {
            return self.go_to_current(cx);
        }
        let replacement = find.replacement.read(cx).value();
        // Not in what was just put there.
        find.from = place.start + replacement.len();
        find.go = true;
        editor.update(cx, |editor, cx| {
            editor.set_selected_range(place, cx);
            editor.replace(replacement, window, cx);
        });
    }

    /// Replaces every place, in one step for undo.
    pub fn replace_all_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab().is_read_only() {
            return;
        }
        let text = self.find_now(cx);
        let Some(find) = self.open_find_bar().filter(|find| !find.places.is_empty()) else {
            return;
        };
        let replacement = find.replacement.read(cx).value();
        let mut new = String::with_capacity(text.len());
        let mut from = 0;
        for place in &find.places {
            new += &text[from..place.start];
            new += &replacement;
            from = place.end;
        }
        new += &text[from..];
        self.replace_text(self.active, &new, window, cx);
    }

    /// Goes after the editor, which scrolls only while it is drawn and does not
    /// always tell of it.
    pub fn render_find_marks(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        self.open_find_bar()?;
        let app = cx.weak_entity();
        let drawn = move |_, _, _: &mut Window, cx: &mut App| {
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| app.mark_in_sight(cx));
            });
        };
        Some(canvas(|_, _, _| (), drawn).absolute().size_0())
    }

    pub fn render_find(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let find = self.open_find_bar()?;
        let is_empty = find.query.read(cx).value().is_empty();
        let found = find.places.len();
        let count = match found {
            _ if is_empty => String::new(),
            0 if find.searching.is_some() => String::new(),
            0 => t!("find.none").into_owned(),
            _ => t!("find.count", current = find.current + 1, count = found).into_owned(),
        };
        let field = |state: &Entity<InputState>, name: String| {
            let input = Input::new(state).small().aria_label(name);
            div().flex_1().min_w_0().child(input)
        };
        let end = || h_flex().flex_none().w(px(236.)).gap(px(4.));
        let context = Some("Find > Input");
        let switch = |name: &'static str, is_on: bool| {
            let button = Button::new(name).ghost().small().compact();
            button.selected(is_on).toggled(is_on)
        };
        let step = |name: &'static str, picture: IconName| {
            let button = Button::new(name).ghost().small().compact();
            button.icon(icon(picture)).disabled(found == 0)
        };
        let first = h_flex()
            .gap(px(8.))
            .child(field(&find.query, t!("find.label").into_owned()))
            .child(
                end()
                    .child(
                        switch("find-case", find.case_sensitive)
                            .icon(icon(IconName::CaseSensitive))
                            .accessibility_label(t!("search.case"))
                            .tooltip_with_action(t!("search.case"), &FindCase, context)
                            .on_click(cx.listener(|this, _, _, cx| this.switch_find_case(cx))),
                    )
                    .child(
                        switch("find-word", find.whole_word)
                            .icon(icon(IconName::WholeWord))
                            .accessibility_label(t!("find.word"))
                            .tooltip_with_action(t!("find.word"), &FindWord, context)
                            .on_click(cx.listener(|this, _, _, cx| this.switch_find_word(cx))),
                    )
                    .child(
                        LiveRegion::new("find-count", count)
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .text_color(color(Role::TextSecondary))
                            .text_center()
                            .whitespace_nowrap(),
                    )
                    .child(
                        step("find-previous", IconName::ChevronUp)
                            .accessibility_label(t!("find.previous"))
                            .tooltip_with_action(t!("find.previous"), &FindPrevious, None)
                            .on_click(cx.listener(|this, _, _, cx| this.find_next(false, cx))),
                    )
                    .child(
                        step("find-next", IconName::ChevronDown)
                            .accessibility_label(t!("find.next"))
                            .tooltip_with_action(t!("find.next"), &FindNext, None)
                            .on_click(cx.listener(|this, _, _, cx| this.find_next(true, cx))),
                    )
                    .child(
                        Button::new("find-close")
                            .ghost()
                            .small()
                            .compact()
                            .icon(icon(IconName::Close))
                            .accessibility_label(t!("find.close"))
                            .tooltip_with_action(t!("find.close"), &FindClose, context)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_find(window, cx)),
                            ),
                    ),
            );
        let second = (!self.active_tab().is_read_only()).then(|| {
            h_flex()
                .gap(px(8.))
                .child(field(
                    &find.replacement,
                    t!("find.replacement").into_owned(),
                ))
                .child(
                    end()
                        .child(
                            Button::new("replace")
                                .outline()
                                .small()
                                .label(t!("find.replace"))
                                .disabled(found == 0)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.replace_found(window, cx)
                                })),
                        )
                        .child(
                            Button::new("replace-all")
                                .outline()
                                .small()
                                .label(t!("find.replace_all"))
                                .disabled(found == 0)
                                .tooltip_with_action(t!("find.replace_all"), &ReplaceAll, context)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.replace_all_found(window, cx)
                                })),
                        ),
                )
        });
        Some(
            v_flex()
                .id("find")
                .key_context(FIND_CONTEXT)
                .role(Accessible::Search)
                .aria_label(t!("find.label"))
                .flex_none()
                .px(px(14.))
                .py(px(8.))
                .gap(px(6.))
                .bg(color(Role::SurfaceMuted))
                .border_b_1()
                .border_color(color(Role::Border))
                .on_action(cx.listener(|this, _: &FindClose, window, cx| {
                    this.close_find(window, cx);
                }))
                .on_action(cx.listener(|this, _: &FindConfirm, window, cx| {
                    this.confirm_find(window, cx);
                }))
                .on_action(cx.listener(|this, _: &FindOtherField, window, cx| {
                    this.switch_find_field(window, cx);
                }))
                .on_action(cx.listener(|this, _: &FindCase, _, cx| this.switch_find_case(cx)))
                .on_action(cx.listener(|this, _: &FindWord, _, cx| this.switch_find_word(cx)))
                .on_action(cx.listener(|this, _: &ReplaceAll, window, cx| {
                    this.replace_all_found(window, cx);
                }))
                .child(first)
                .children(second),
        )
    }
}

/// The lines in sight, and the one the cursor is on: the text may be about to
/// scroll there.
fn lines_to_see(editor: &EditorState) -> [Range<usize>; 2] {
    let cursor = editor.selected_range().end;
    let line = editor.text().offset_to_position(cursor).line as usize;
    [lines_in_sight(editor), line..line + 1]
}
