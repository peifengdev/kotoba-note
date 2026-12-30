//! What the editor does here beside what the component does: whole lines
//! without a selection, and more ways to several cursors.

use std::ops::Range;

use gpui_kit::base::TextSelection;
use gpui_kit::component::input::{EditorState, InputHitArea, RopeExt as _};
use gpui_kit::{ClipboardItem, Context, MouseButton, MouseDownEvent, Window};
use kotoba_note_core::{lines, occurrence};

use crate::preview::reveal_line;
use crate::view::AppView;

/// Goes with whole lines on the clipboard, so that they are pasted as such.
const WHOLE_LINES: &str = "kotoba-note: whole lines";

/// The cursors of a text without a selection, the active one first.
fn only_cursors(editor: &EditorState) -> Option<Vec<usize>> {
    let selections = editor.selections().into_iter();
    selections
        .map(|(place, _)| place.is_empty().then_some(place.start))
        .collect()
}

fn select(editor: &mut EditorState, places: Vec<Range<usize>>, cx: &mut Context<EditorState>) {
    let places = places.into_iter().map(|place| (place, false));
    editor.set_selections(places.collect(), cx);
}

/// Whole lines go above the line of the cursor. Says whether it was done;
/// everything else is pasted by the component.
pub fn paste_lines(
    editor: &mut EditorState,
    item: &ClipboardItem,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) -> bool {
    if item
        .metadata()
        .is_none_or(|metadata| metadata != WHOLE_LINES)
    {
        return false;
    }
    let (Some(copied), Some(cursors)) = (item.text(), only_cursors(editor)) else {
        return false;
    };
    let pasted = lines::paste_above(&editor.text().to_string(), &cursors, &copied);
    editor.set_selected_range(pasted.range, cx);
    editor.replace(pasted.text, window, cx);
    let cursors = pasted.cursors.into_iter();
    select(editor, cursors.map(|cursor| cursor..cursor).collect(), cx);
    true
}

impl AppView {
    /// ⌘C without a selection: the lines with a cursor.
    pub fn copy_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // In split it may be text of the preview that is selected.
        if TextSelection::has_selection(window, cx) || self.take_lines(cx).is_none() {
            cx.propagate();
        }
    }

    /// ⌘X without a selection, which would empty the clipboard. This comes
    /// before the component, and leaves a selection to it.
    pub fn cut_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_tab().editor().cloned() else {
            return;
        };
        if only_cursors(editor.read(cx)).is_none() {
            return;
        }
        cx.stop_propagation();
        if self.active_tab().is_read_only() {
            return;
        }
        if let Some(taken) = self.take_lines(cx) {
            editor.update(cx, |editor, cx| {
                select(editor, taken, cx);
                editor.replace("", window, cx);
            });
        }
    }

    /// Puts the lines with a cursor on the clipboard, and says which they are.
    fn take_lines(&self, cx: &mut Context<Self>) -> Option<Vec<Range<usize>>> {
        let editor = self.active_tab().editor()?.read(cx);
        let cursors = only_cursors(editor)?;
        let text = editor.text().to_string();
        let taken = lines::with_cursors(&text, &cursors);
        if taken.is_empty() {
            return None;
        }
        let copied = lines::copy(&text, &taken);
        let item = ClipboardItem::new_string_with_metadata(copied, WHOLE_LINES.into());
        cx.write_to_clipboard(item);
        Some(taken)
    }

    /// ⌘⇧L: each line of the selection becomes a selection of its own.
    pub fn split_into_lines(&mut self, cx: &mut Context<Self>) {
        self.change_selections(cx, |text, places| {
            let mut parts = lines::split(text, places);
            // The last one is the active one, as after selecting downwards.
            parts.rotate_right(1);
            parts
        });
    }

    /// ⌃⌘G: selects every place with the same text.
    pub fn select_all_occurrences(&mut self, cx: &mut Context<Self>) {
        self.change_selections(cx, occurrence::select_all);
    }

    fn change_selections(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&str, &[Range<usize>]) -> Vec<Range<usize>>,
    ) {
        let Some(editor) = self.active_tab().editor().cloned() else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let selections = editor.selections().into_iter();
            let places: Vec<_> = selections.map(|(place, _)| place).collect();
            let places = change(&editor.text().to_string(), &places);
            select(editor, places, cx);
        });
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
            reveal_line(editor, line as usize, cx);
        });
    }

    /// ⌘-click: one more cursor. The component has this on ⌥-click.
    pub fn add_cursor(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers;
        let is_only_command =
            modifiers.platform && !(modifiers.alt || modifiers.shift || modifiers.control);
        if event.button != MouseButton::Left || !is_only_command {
            return;
        }
        let Some(editor) = self.active_tab().editor().cloned() else {
            return;
        };
        let hit = editor.read(cx).hit_test(event.position);
        let Some(InputHitArea::Text { offset, .. }) = hit.map(|hit| hit.area) else {
            return;
        };
        cx.stop_propagation();
        editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
            let mut selections = editor.selections();
            let is_free = |place: &Range<usize>| offset < place.start || place.end < offset;
            if selections.iter().all(|(place, _)| is_free(place)) {
                selections.insert(0, (offset..offset, false));
                editor.set_selections(selections, cx);
            }
        });
    }
}
