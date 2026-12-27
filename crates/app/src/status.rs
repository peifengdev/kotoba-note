//! The status bar: what is kept, how long the text is, where the cursor is.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::*;
use gpui_kit::{Context, div, px};
use jiff::ZonedDateTime;
use kotoba_note_core::notes::{Age, Length};
use rust_i18n::t;

use crate::icons::{IconName, icon};
use crate::language;
use crate::theme::{Role, color};
use crate::view::AppView;

impl AppView {
    pub fn render_status(&self, cx: &Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let summary = self.summary(&tab.id);
        let row = || h_flex().min_w_0().gap(px(5.));
        let kept = match self.save_failures.get(&tab.id) {
            Some(reason) => row()
                .text_color(color(Role::Notice))
                .child(icon(IconName::TriangleAlert).size(px(13.)))
                .child(
                    div()
                        .truncate()
                        .child(format!("{} {reason}", t!("status.save_failed"))),
                ),
            None => {
                let mut text = t!("status.kept").into_owned();
                if let Some(summary) = summary {
                    let age = Age::of(summary.edited, &ZonedDateTime::now());
                    let age = match age {
                        Age::JustNow => t!("status.now").into_owned(),
                        age => language::age(age),
                    };
                    text = format!("{text} · {age}");
                }
                row()
                    .child(
                        icon(IconName::Check)
                            .size(px(13.))
                            .text_color(color(Role::SyntaxString)),
                    )
                    .child(text)
            }
        };
        let position = tab.editor().map(|editor| {
            let cursor = editor.read(cx).cursor_position();
            t!(
                "status.position",
                line = cursor.line + 1,
                column = cursor.character + 1
            )
            .into_owned()
        });
        let length = summary.map_or(Length::default(), |summary| summary.length);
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
            .when(!tab.is_unreadable(), |bar| bar.child(kept))
            .child(div().flex_1())
            .child("Markdown")
            .when(!tab.is_unreadable(), |bar| {
                bar.child(div().flex_none().child(language::length(length)))
            })
            .children(position.map(|position| div().flex_none().child(position)))
    }
}
