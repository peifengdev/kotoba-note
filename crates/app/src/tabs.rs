//! The tab strip, which is also where the window is dragged.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Sizable as _, TitleBar, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, FontWeight, div, px};
use rust_i18n::t;

use crate::TOP_ROW;
use crate::commands::NewNote;
use crate::icons::{IconName, icon};
use crate::theme::{Role, color};
use crate::view::AppView;

const LONGEST_TAB: f32 = 240.;
/// Room for the traffic lights when the sidebar does not hold them.
const PAST_TRAFFIC_LIGHTS: f32 = 78.;

impl AppView {
    pub fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs: Vec<Tab> = (0..self.tabs.len())
            .map(|ix| self.render_tab(ix, cx))
            .collect();
        let view = cx.weak_entity();
        let strip = TabBar::new("tabs")
            .folder()
            .h(px(TOP_ROW))
            .items_end()
            .max_width(px(LONGEST_TAB))
            .track_scroll(&self.tab_scroll)
            .selected_index(self.active)
            .on_click(cx.listener(|this, ix: &usize, window, cx| this.activate(*ix, window, cx)))
            .on_reorder({
                let view = view.clone();
                move |from, to, _, cx| {
                    let _ = view.update(cx, |this, cx| this.move_tab(from, to, cx));
                }
            })
            .context_menu(move |ix, menu, _, _| {
                let view = view.clone();
                menu.item(
                    PopupMenuItem::new(t!("tabs.close")).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.close_tab(ix, window, cx));
                    }),
                )
            })
            .children(tabs)
            .last_empty_space(div());

        h_flex()
            .h(px(TOP_ROW))
            .flex_none()
            .when(self.sidebar.hidden, |row| {
                row.pl(px(PAST_TRAFFIC_LIGHTS)).child(
                    Button::new("show-sidebar")
                        .ghost()
                        .small()
                        .icon(icon(IconName::PanelLeft).text_color(color(Role::TextMuted)))
                        .accessibility_label(t!("sidebar.show"))
                        .tooltip(t!("sidebar.show"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx)),
                        ),
                )
            })
            // Only as wide as its tabs, so that the button for a new note
            // follows them, and shrinking, so that it stays in view.
            .child(div().flex_initial().min_w_0().child(strip))
            .child(
                Button::new("new-tab")
                    .ghost()
                    .small()
                    .mt(px(8.))
                    .icon(icon(IconName::Plus).text_color(color(Role::TextMuted)))
                    .accessibility_label(t!("note.new"))
                    .tooltip_with_action(t!("note.new"), &NewNote, None)
                    .on_click(cx.listener(|this, _, window, cx| this.new_note(window, cx))),
            )
            .child(
                div().flex_1().min_w(px(40.)).child(
                    TitleBar::new()
                        .h(px(TOP_ROW))
                        .bg(color(Role::Ground))
                        .border_color(color(Role::Ground)),
                ),
            )
    }

    fn render_tab(&self, ix: usize, cx: &mut Context<Self>) -> Tab {
        let tab = &self.tabs[ix];
        let title = tab.display_title();
        let group = format!("tab-{ix}");
        let close = Button::new(("close", ix))
            .ghost()
            .xsmall()
            .icon(
                icon(IconName::Close)
                    .size(px(13.))
                    .text_color(color(Role::TextMuted)),
            )
            .accessibility_label(format!("{}: {title}", t!("tabs.close")))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_tab(ix, window, cx);
            }));
        Tab::new()
            .group(group.clone())
            .prefix(icon(IconName::Pencil).text_color(color(Role::Accent)))
            .label(title)
            .when(ix == self.active, |tab| {
                tab.font_weight(FontWeight::SEMIBOLD)
            })
            .text_size(px(13.))
            .suffix(
                div()
                    .when(ix != self.active, |button| {
                        button
                            .invisible()
                            .group_hover(group, |style| style.visible())
                    })
                    .child(close),
            )
            .on_aux_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    if event.is_middle_click() {
                        this.close_tab(ix, window, cx);
                    }
                }),
            )
    }
}
