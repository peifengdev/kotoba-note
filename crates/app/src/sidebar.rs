//! The sidebar: the button for a new note, the Notes list, the workspaces and
//! the theme switch.

use std::rc::Rc;

use gpui_kit::base::{HandleEdge, InteractiveElementExt as _, ResizeHandleContext, resize_handle};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Axis, Context, Div, DragMoveEvent, Empty, FontWeight, Role as Accessible, SharedString,
    Window, div, px,
};
use jiff::ZonedDateTime;
use kotoba_note_core::config::ThemeChoice;
use kotoba_note_core::notes::{Age, Summary};
use kotoba_note_core::session::Sidebar;
use rust_i18n::t;

use crate::commands::{LIST_CONTEXT, theme_name};
use crate::icons::{IconName, icon};
use crate::theme::{Role, color};
use crate::view::{AppView, display_title};
use crate::{TOP_ROW, language, theme};

/// How many notes the list shows before "Show all".
const RECENT: usize = 5;

/// What the switch offers. Auto is in the menu and in the round of ⌥⌘T.
const SWITCH: [ThemeChoice; 3] = [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::Kotoba];

/// Carried while the sidebar's edge is dragged.
#[derive(Clone)]
struct SidebarEdge;

impl Render for SidebarEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl AppView {
    /// The notes the list shows now.
    pub fn shown_notes(&self) -> &[Summary] {
        let list = self.list.as_deref().unwrap_or_default();
        if self.list_expanded {
            list
        } else {
            &list[..list.len().min(RECENT)]
        }
    }

    pub fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("sidebar")
            .role(Accessible::Navigation)
            .aria_label(t!("sidebar.label"))
            .relative()
            .flex_none()
            .w(px(self.sidebar.width))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<SidebarEdge>, _, cx| {
                    let width = event.event.position.x - event.bounds.left();
                    this.resize_sidebar(width.into(), cx);
                }),
            )
            .child(self.render_top_row(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(10.))
                    .pb(px(10.))
                    .child(self.render_new_note(cx))
                    .child(
                        v_flex()
                            .id("sidebar-lists")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(self.render_notes(window, cx))
                            .child(heading(t!("sidebar.workspaces").into_owned()).pt(px(16.)))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(4.))
                                    .text_size(px(12.))
                                    .text_color(color(Role::TextMuted))
                                    .child(t!("sidebar.no_workspaces").into_owned()),
                            ),
                    )
                    .child(self.render_theme_switch(cx)),
            )
            .child(
                resize_handle("sidebar-edge", Axis::Horizontal)
                    .inside(HandleEdge::Trailing)
                    .with_appearance(Rc::new(
                        |handle: &ResizeHandleContext, _: &mut Window, _: &mut App| {
                            // The two grounds already show where the edge is;
                            // the line appears only under the pointer.
                            let line = div().flex_none().w(px(1.)).h_full();
                            Some(if handle.is_active() {
                                line.bg(color(Role::Indigo)).into_any_element()
                            } else {
                                line.into_any_element()
                            })
                        },
                    ))
                    .on_double_click(cx.listener(|this, _, _, cx| {
                        this.resize_sidebar(Sidebar::default().width, cx)
                    }))
                    .on_drag(SidebarEdge, |edge, _, _, cx| cx.new(|_| edge.clone())),
            )
    }

    fn render_top_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        TitleBar::new()
            .h(px(TOP_ROW))
            .pr(px(14.))
            .bg(color(Role::Ground))
            .border_color(color(Role::Ground))
            .child(div().flex_1())
            .child(
                Button::new("hide-sidebar")
                    .ghost()
                    .small()
                    .icon(icon(IconName::PanelLeft).text_color(color(Role::TextMuted)))
                    .accessibility_label(t!("sidebar.hide"))
                    .tooltip(t!("sidebar.hide"))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx))),
            )
    }

    fn render_new_note(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("new-note")
            .role(Accessible::Button)
            .aria_label(t!("note.new"))
            .aria_keyshortcuts("⌘N")
            .flex_none()
            .h(px(36.))
            .mb(px(14.))
            .px(px(12.))
            .gap(px(8.))
            .rounded(px(10.))
            .bg(color(Role::AccentFill))
            .text_color(color(Role::OnAccent))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .child(icon(IconName::Plus))
            .child(div().flex_1().child(t!("note.new").into_owned()))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("⌘N"),
            )
            .on_click(cx.listener(|this, _, window, cx| this.new_note(window, cx)))
    }

    fn render_notes(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.list.as_ref().map_or(0, Vec::len);
        let now = ZonedDateTime::now();
        let has_focus = self.list_focus.is_focused(window);
        let rows: Vec<_> = self
            .shown_notes()
            .iter()
            .enumerate()
            .map(|(ix, note)| self.render_note(ix, note, has_focus, &now, cx))
            .collect();
        v_flex()
            .id("notes")
            .key_context(LIST_CONTEXT)
            .track_focus(&self.list_focus)
            .role(Accessible::List)
            .aria_label(t!("sidebar.notes"))
            .child(
                heading(t!("sidebar.notes").into_owned()).child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(count.to_string()),
                ),
            )
            .child(v_flex().gap(px(2.)).children(rows))
            .when(count > RECENT, |list| {
                let label = if self.list_expanded {
                    t!("sidebar.show_fewer")
                } else {
                    t!("sidebar.show_all", count = count)
                };
                list.child(
                    h_flex()
                        .id("show-all")
                        .role(Accessible::Button)
                        .aria_label(label.clone())
                        .aria_expanded(self.list_expanded)
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(color(Role::Indigo))
                        .cursor_pointer()
                        .hover(|row| row.bg(color(Role::Hover)).text_color(color(Role::Text)))
                        .child(label.into_owned())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.list_expanded = !this.list_expanded;
                            cx.notify();
                        })),
                )
            })
    }

    fn render_note(
        &self,
        ix: usize,
        note: &Summary,
        list_has_focus: bool,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.active_tab().id == note.id;
        let selected = list_has_focus && self.list_selection.as_ref() == Some(&note.id);
        // An open note may have changed since it was last written.
        let title = match self.tabs.iter().find(|tab| tab.id == note.id) {
            Some(tab) => tab.display_title(),
            None => display_title(note.title.as_deref()),
        };
        let detail: SharedString = format!(
            "{} · {}",
            language::age(Age::of(note.edited, now)),
            language::length(note.length)
        )
        .into();
        let view = cx.weak_entity();
        let open = note.id.clone();
        let menu_id = note.id.clone();
        v_flex()
            .id(("note", ix))
            .role(Accessible::ListItem)
            .aria_label(format!("{title}, {detail}"))
            .aria_selected(active)
            .px(px(9.))
            .py(px(6.))
            .gap(px(2.))
            .rounded(px(8.))
            // Always there, so that the text does not move with the ring.
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer()
            .when(active, |row| row.bg(color(Role::AccentSoft)))
            .when(!active, |row| row.hover(|row| row.bg(color(Role::Hover))))
            .when(selected, |row| row.border_color(color(Role::Indigo)))
            .child(
                div()
                    .truncate()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .child(title),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(color(if active {
                        Role::TextSecondary
                    } else {
                        Role::TextMuted
                    }))
                    .child(detail),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open_note(&open, window, cx)))
            .context_menu(move |menu, _, _| {
                let item = |label: SharedString, delete: bool| {
                    let (view, id) = (view.clone(), menu_id.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| match delete {
                            true => this.ask_to_delete(id.clone(), window, cx),
                            false => this.open_note(&id, window, cx),
                        });
                    })
                };
                menu.item(item(t!("sidebar.open_note").into_owned().into(), false))
                    .separator()
                    .item(item(t!("sidebar.delete_note").into_owned().into(), true))
            })
    }

    fn render_theme_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on_screen = theme::on_screen();
        div().flex_none().pt(px(8.)).child(
            TabBar::new("theme")
                .segmented()
                .small()
                .w_full()
                .selected_index(
                    SWITCH
                        .iter()
                        .position(|theme| *theme == on_screen)
                        .unwrap_or(0),
                )
                .on_click(cx.listener(|this, ix: &usize, window, cx| {
                    this.set_theme(SWITCH[*ix], window, cx)
                }))
                .children(SWITCH.map(|theme| {
                    Tab::new()
                        .flex_1()
                        .text_size(px(12.))
                        .label(theme_name(theme))
                })),
        )
    }
}

fn heading(label: String) -> Div {
    h_flex()
        .justify_between()
        .px(px(10.))
        .pb(px(6.))
        .text_size(px(11.))
        .text_color(color(Role::TextMuted))
        .child(div().font_weight(FontWeight::BOLD).child(label))
}
