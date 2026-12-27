//! The status bar: what is kept, how long the text is, where the cursor is.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, div, px};
use jiff::ZonedDateTime;
use kotoba_note_core::Item;
use kotoba_note_core::notes::{Age, Length};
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
                .child(div().truncate().child(format!("{what} {reason}")));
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
                    .child(div().truncate().child(t!("status.unsaved").into_owned()));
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
            .child(div().truncate().child(text))
    }

    pub fn render_status(&self, cx: &Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let position = tab.editor().map(|editor| {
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
        h_flex()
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
            .when(!tab.is_unreadable(), |bar| {
                bar.child(div().flex_none().child(language))
            })
            .children(length.map(|length| div().flex_none().child(language::length(length))))
            .children(position.map(|position| div().flex_none().child(position)))
    }
}
