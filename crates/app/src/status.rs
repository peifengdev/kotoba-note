//! The status bar: what is kept, how large and how long the text is, where
//! the cursor is.

use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Rope, RopeExt as _};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role as Accessible, Stateful, div, px};
use jiff::ZonedDateTime;
use kotoba_note_core::Item;
use kotoba_note_core::files::{TextFile, Unit, size};
use kotoba_note_core::notes::{Age, Length};
use kotoba_note_core::session::ViewMode;
use rust_i18n::t;

use crate::icons::{IconName, icon};
use crate::language;
use crate::syntax;
use crate::tab::file_name;
use crate::theme::{Role, color};
use crate::tree_view::unsaved_dot;
use crate::view::AppView;

impl AppView {
    /// Where the text of the tab in front is kept.
    fn render_kept(&self) -> Div {
        let tab = self.active_tab();
        let row = || h_flex().min_w_0().gap(px(5.));
        if let Some(reason) = self.save_failures.get(&tab.item) {
            let what = match &tab.item {
                Item::Note(_) => t!("status.save_failed"),
                Item::File(_) => t!("status.keep_failed"),
            };
            return row()
                .text_color(color(Role::Notice))
                .child(icon(IconName::TriangleAlert).size(px(13.)))
                .child(LiveRegion::new("kept", format!("{what} {reason}")).truncate());
        }
        let text = match &tab.item {
            Item::Note(id) => {
                let kept = t!("status.kept");
                match self.summary(id) {
                    Some(summary) => {
                        let age = match Age::of(summary.edited, &ZonedDateTime::now()) {
                            Age::JustNow => t!("status.now").into_owned(),
                            age => language::age(age),
                        };
                        format!("{kept} · {age}")
                    }
                    None => kept.into_owned(),
                }
            }
            Item::File(_) if self.is_unsaved(tab) => {
                return row()
                    .text_color(color(Role::Notice))
                    .child(unsaved_dot())
                    .child(part("kept", t!("status.unsaved").into_owned()).truncate());
            }
            Item::File(_) if tab.file.merged => t!("status.merged").into_owned(),
            Item::File(_) => t!("status.saved").into_owned(),
        };
        row()
            .child(
                icon(IconName::Check)
                    .size(px(13.))
                    .text_color(color(Role::SyntaxString)),
            )
            .child(part("kept", text).truncate())
    }

    pub fn render_status(&self, cx: &Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let editor = tab.editor().filter(|_| tab.mode() != ViewMode::Preview);
        let position = editor.map(|editor| {
            let cursor = editor.read(cx).cursor_position();
            t!(
                "status.position",
                line = cursor.line + 1,
                column = cursor.character + 1
            )
            .into_owned()
        });
        let (language, length) = match &tab.item {
            Item::Note(id) => {
                let length = self.summary(id).map(|summary| summary.length);
                ("Markdown".to_owned(), Some(length.unwrap_or_default()))
            }
            Item::File(path) => {
                let language = syntax::language_name(&file_name(path));
                let language = language.map(str::to_owned);
                let plain = || t!("status.plain_text").into_owned();
                (language.unwrap_or_else(plain), tab.file.length)
            }
        };
        let length: Option<Length> = length.filter(|_| !tab.is_unreadable());
        let size = tab.text(cx).map(|text| size_of(&tab.file.base, &text));
        let read_only = tab
            .is_read_only()
            .then(|| t!("status.read_only").into_owned());
        h_flex()
            .id("status")
            .role(Accessible::Group)
            .aria_label(t!("status.label"))
            .h(px(28.))
            .flex_none()
            .px(px(14.))
            .gap(px(16.))
            .bg(color(Role::Surface))
            .border_t_1()
            .border_color(color(Role::Border))
            .text_size(px(12.))
            .text_color(color(Role::TextMuted))
            .when(!tab.is_unreadable(), |bar| bar.child(self.render_kept()))
            .child(div().flex_1())
            .children(read_only.map(|read_only| part("read-only", read_only).flex_none()))
            .when(!tab.is_unreadable(), |bar| {
                bar.child(part("format", language).flex_none())
            })
            .children(size.map(|size| part("size", size).flex_none()))
            .children(length.map(|length| part("length", language::length(length)).flex_none()))
            .children(position.map(|position| part("position", position).flex_none()))
    }
}

/// How large the file is with `text` in it: "12.4 KB".
fn size_of(file: &TextFile, text: &Rope) -> String {
    let newlines = text.lines_len().saturating_sub(1);
    let (size, unit) = size(file.size_with(text.len(), newlines));
    match unit {
        Unit::Bytes => t!("size.b", size = size),
        Unit::Kilobytes => t!("size.kb", size = size),
        Unit::Megabytes => t!("size.mb", size = size),
        Unit::Gigabytes => t!("size.gb", size = size),
    }
    .into_owned()
}

/// A text of the bar, which a screen reader finds too.
fn part(id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .role(Accessible::Label)
        .aria_label(text.clone())
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_that_of_the_file_on_disk() {
        for (on_disk, expected) in [
            ("", "0 B"),
            ("one", "3 B"),
            ("one\ntwo\n", "8 B"),
            ("one\r\ntwo\r\n", "10 B"),
            ("one\r\ntwo", "8 B"),
        ] {
            let file = TextFile::from_disk(on_disk).unwrap();
            let text = Rope::from(file.text.as_str());
            assert_eq!(size_of(&file, &text), expected, "{on_disk:?}");
        }
        let long = "x".repeat(12_700);
        assert_eq!(
            size_of(&TextFile::default(), &Rope::from(long.as_str())),
            "12.4 KB"
        );
    }
}
