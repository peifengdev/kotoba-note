//! The sidebar: the button for a new note, the Notes list, the workspaces,
//! and the menus of the themes and the languages.

use std::rc::Rc;

use gpui_kit::base::{HandleEdge, InteractiveElementExt as _, ResizeHandleContext, resize_handle};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Sizable as _, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, App, Axis, Context, Div, DragMoveEvent, Empty, FontWeight, Role as Accessible, Window,
    div, px,
};
use jiff::ZonedDateTime;
use kotoba_note_core::Item;
use kotoba_note_core::config::ThemeChoice;
use kotoba_note_core::session::Sidebar;
use rust_i18n::t;

use crate::TOP_ROW;
use crate::commands::{LIST_CONTEXT, theme_name};
use crate::icons::{IconName, icon};
use crate::language::LANGUAGES;
use crate::notes_list::{Entry, RECENT};
use crate::theme::{Role, color};
use crate::tree_view::unsaved_dot;
use crate::view::AppView;

/// What an item of an entry's context menu does.
type Act = fn(&mut AppView, &Item, &mut Window, &mut Context<AppView>);

/// Carried while the sidebar's edge is dragged.
#[derive(Clone)]
struct SidebarEdge;

impl Render for SidebarEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl AppView {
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
                        // A long list leaves room for the workspaces.
                        v_flex()
                            .id("sidebar-notes")
                            .flex_initial()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(self.render_notes(window, cx)),
                    )
                    .child(self.render_workspaces(window, cx))
                    .child(
                        h_flex()
                            .flex_none()
                            .pt(px(8.))
                            .gap(px(2.))
                            .child(self.render_themes(cx))
                            .child(self.render_languages(cx)),
                    ),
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
        let count = self.entries().len();
        let now = ZonedDateTime::now();
        let has_focus = self.list_focus.is_focused(window);
        let rows: Vec<_> = self
            .shown_entries()
            .into_iter()
            .enumerate()
            .map(|(ix, entry)| self.render_entry(ix, entry, has_focus, &now, cx))
            .collect();
        v_flex()
            .id("notes")
            .key_context(LIST_CONTEXT)
            .track_focus(&self.list_focus)
            // Opening a note puts the focus in its text.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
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

    fn render_entry(
        &self,
        ix: usize,
        entry: Entry,
        list_has_focus: bool,
        now: &ZonedDateTime,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let item = entry.item();
        let active = self.active_tab().item == item;
        let selected = list_has_focus && self.list_selection.as_ref() == Some(&item);
        let unsaved = item.file().is_some_and(|path| self.unsaved.contains(path));
        let (title, detail) = self.describe(entry, now);
        let mut label = format!("{title}, {detail}");
        if unsaved {
            label = format!("{label}, {}", t!("tabs.unsaved"));
        }
        let view = cx.weak_entity();
        let open = item.clone();
        v_flex()
            .id(("note", ix))
            .role(Accessible::ListItem)
            .aria_label(label)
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
            .when(selected, |row| {
                row.border_color(color(Role::Indigo))
                    .aria_active_descendant()
            })
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .child(title),
                    )
                    .when(unsaved, |row| row.child(unsaved_dot())),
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
            .on_click(cx.listener(move |this, _, window, cx| this.open(open.clone(), window, cx)))
            .context_menu(move |menu, _, _| {
                let act = |label: String, act: Act| {
                    let (view, item) = (view.clone(), item.clone());
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| act(this, &item, window, cx));
                    })
                };
                let menu = menu
                    .item(act(
                        t!("sidebar.open_note").into_owned(),
                        |this, item, window, cx| this.open(item.clone(), window, cx),
                    ))
                    .separator();
                let delete: Act =
                    |this, item, window, cx| this.ask_to_delete_item(item.clone(), window, cx);
                if item.note().is_some() {
                    return menu.item(act(t!("sidebar.delete_note").into_owned(), delete));
                }
                menu.item(act(t!("tree.reveal").into_owned(), |_, item, _, cx| {
                    if let Some(path) = item.file() {
                        cx.reveal_path(path)
                    }
                }))
                .item(act(
                    t!("tree.copy_path").into_owned(),
                    |this, item, _, cx| {
                        if let Some(path) = item.file() {
                            this.copy_path(path, cx)
                        }
                    },
                ))
                .item(
                    act(
                        t!("tree.keep_in_notes").into_owned(),
                        |this, item, _, cx| {
                            if let Some(path) = item.file() {
                                this.toggle_listed(path, cx)
                            }
                        },
                    )
                    .checked(true),
                )
                .separator()
                .item(act(t!("tree.trash").into_owned(), delete))
            })
    }

    /// The themes in a menu, with the chosen one checked. Auto follows the
    /// system.
    fn render_themes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let chosen = self.theme;
        menu_button(
            "theme",
            IconName::Palette,
            t!("settings.theme").into_owned(),
        )
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
            let item = |theme: ThemeChoice| {
                let view = view.clone();
                PopupMenuItem::new(theme_name(theme))
                    .checked(theme == chosen)
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.set_theme(theme, window, cx);
                        });
                    })
            };
            [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::Kotoba]
                .into_iter()
                .fold(
                    menu.item(item(ThemeChoice::Auto)).separator(),
                    |menu, theme| menu.item(item(theme)),
                )
        })
    }

    /// The languages in a menu, each in its own name. The one in use is
    /// checked: the system's, unless the user chose one.
    fn render_languages(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let chosen = self.language.clone();
        menu_button(
            "language",
            IconName::Languages,
            t!("settings.language").into_owned(),
        )
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
            let item = |label: String, language: Option<&'static str>| {
                let view = view.clone();
                PopupMenuItem::new(label)
                    .checked(chosen.as_deref() == language)
                    .on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.set_language(language, window, cx);
                        });
                    })
            };
            let system = item(t!("settings.system").into_owned(), None);
            LANGUAGES
                .iter()
                .fold(menu.item(system).separator(), |menu, &one| {
                    let name = t!(format!("language.{one}")).into_owned();
                    menu.item(item(name, Some(one)))
                })
        })
    }
}

/// A button at the foot of the sidebar that opens a menu, with what the menu
/// is about as its name.
fn menu_button(id: &'static str, image: IconName, name: String) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(icon(image).text_color(color(Role::TextMuted)))
        .accessibility_label(name.clone())
        .tooltip(name)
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
