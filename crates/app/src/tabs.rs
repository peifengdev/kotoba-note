//! The tab strip, which is also where the window is dragged.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Sizable as _, TitleBar, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Context, FontWeight, Pixels, Role as Accessible, SharedString, Window, div, px};
use kotoba_note_core::session::ViewMode;
use rust_i18n::t;

use crate::TOP_ROW;
use crate::commands::{CopyPath, KeepInNotes, NewNote, Reveal, UseDisk};
use crate::icons::{IconName, icon};
use crate::tab::{Kind, file_name};
use crate::theme::{Role, color};
use crate::tree_view::unsaved_dot;
use crate::view::AppView;

const LONGEST_TAB: f32 = 240.;
/// From this width of the row on, every view has its name in the switch.
const WIDE: Pixels = px(640.);
/// What the switch offers for a text without a preview: editing it, or only
/// reading it.
const READING: [ViewMode; 2] = [ViewMode::Edit, ViewMode::Preview];
/// Room for the traffic lights when the sidebar does not hold them.
const PAST_TRAFFIC_LIGHTS: f32 = 78.;

impl AppView {
    pub fn render_tabs(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let has_switch = tab.is_markdown() || (tab.kind() == Kind::Text && !tab.is_unreadable());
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
            .context_menu(move |ix, menu, _, cx| {
                let app = view.upgrade();
                let app = app.as_ref().map(|app| app.read(cx));
                let tab = app.and_then(|app| Some((app, app.tabs.get(ix)?)));
                let unsaved = tab.is_some_and(|(app, tab)| app.is_unsaved(tab));
                // Whether the file is in the Notes list, if it is a file.
                let listed = tab.and_then(|(app, tab)| Some(app.is_listed(tab.item.file()?)));
                // The commands are about the tab in front, so it comes there.
                let show = {
                    let view = view.clone();
                    move |action: Box<dyn gpui_kit::Action>, label| {
                        let view = view.clone();
                        PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = view.update(cx, |this, cx| this.activate(ix, window, cx));
                            window.dispatch_action(action.boxed_clone(), cx);
                        })
                    }
                };
                let view = view.clone();
                menu.item(
                    PopupMenuItem::new(t!("tabs.close")).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.close_tab(ix, window, cx));
                    }),
                )
                .when_some(listed, |menu, listed| {
                    menu.separator()
                        .item(show(Box::new(Reveal), t!("tree.reveal")))
                        .item(show(Box::new(CopyPath), t!("tree.copy_path")))
                        .item(show(Box::new(KeepInNotes), t!("tree.keep_in_notes")).checked(listed))
                })
                .when(unsaved, |menu| {
                    menu.separator()
                        .item(show(Box::new(UseDisk), t!("menu.use_disk")))
                })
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
            .child(
                div()
                    .id("open-tabs")
                    .role(Accessible::Group)
                    .aria_label(t!("tabs.label"))
                    .flex_initial()
                    .min_w_0()
                    .child(strip),
            )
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
            .when(has_switch, |row| {
                row.child(self.render_view_switch(self.text_width(window) >= WIDE, cx))
            })
    }

    /// Edit, Split or Preview for Markdown, Edit or View for a text without a
    /// preview. Where the tabs need the room, only the view in use has its
    /// name.
    fn render_view_switch(&self, is_wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let is_text = tab.kind() == Kind::Text;
        let (views, mode): (&'static [ViewMode], _) = match is_text {
            true if tab.is_read_only() => (&READING, ViewMode::Preview),
            true => (&READING, ViewMode::Edit),
            false => (&ViewMode::ALL, tab.mode()),
        };
        let part = move |mode: ViewMode| match mode {
            ViewMode::Edit => (IconName::Pencil, t!("preview.edit")),
            ViewMode::Split => (IconName::Columns2, t!("preview.split")),
            ViewMode::Preview if is_text => (IconName::Eye, t!("preview.view")),
            ViewMode::Preview => (IconName::Eye, t!("preview.preview")),
        };
        div()
            .id("view")
            .role(Accessible::Group)
            .aria_label(t!("preview.label"))
            .flex_none()
            .pt(px(8.))
            .pr(px(12.))
            .child(
                TabBar::new("view-switch")
                    .segmented()
                    .small()
                    .selected_index(views.iter().position(|one| *one == mode).unwrap_or(0))
                    .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                        this.set_mode(views[*ix], window, cx)
                    }))
                    .children(views.iter().map(|&one| {
                        let (image, name) = part(one);
                        Tab::new()
                            .aria_label(name.clone())
                            .text_size(px(12.))
                            .when(one == mode, |tab| tab.font_weight(FontWeight::SEMIBOLD))
                            .child(
                                h_flex()
                                    .gap(px(5.))
                                    .child(icon(image).size(px(13.)))
                                    .when(is_wide || one == mode, |tab| {
                                        tab.child(name.into_owned())
                                    }),
                            )
                    })),
            )
    }

    /// Where a file is: its workspace, with the folder when another tab of
    /// that workspace has the same name.
    fn tab_folder(&self, ix: usize) -> Option<String> {
        let path = self.tabs[ix].item.file()?;
        let folder = file_name(path.parent()?);
        let Some(place) = self.place_of(path) else {
            return Some(folder);
        };
        let workspace = self.workspace_name(&place.root);
        let is_same = |other: &std::path::Path| {
            other != path
                && other.file_name() == path.file_name()
                && self
                    .place_of(other)
                    .is_some_and(|other| other.root == place.root)
        };
        let mut others = self.tabs.iter().filter_map(|tab| tab.item.file());
        Some(match others.any(is_same) && path.parent()? != place.root {
            true => format!("{workspace} / {folder}"),
            false => workspace,
        })
    }

    fn render_tab(&self, ix: usize, cx: &mut Context<Self>) -> Tab {
        let tab = &self.tabs[ix];
        let title = tab.display_title();
        let folder = self.tab_folder(ix);
        let unsaved = self.is_unsaved(tab);
        let changed = tab.file.notice.is_some();
        // One text for VoiceOver; the parts have their own colours.
        let mut spoken = title.to_string();
        if let Some(folder) = &folder {
            spoken = format!("{spoken}, {folder}");
        }
        if unsaved {
            spoken = format!("{spoken}, {}", t!("tabs.unsaved"));
        }
        if changed {
            spoken = format!("{spoken}, {}", t!("disk.changed"));
        }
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
            .when(folder.is_none(), |tab| {
                tab.prefix(icon(IconName::Pencil).text_color(color(Role::Accent)))
            })
            .aria_label(SharedString::from(spoken))
            .child(
                h_flex()
                    .min_w_0()
                    .gap(px(6.))
                    .child(div().flex_initial().min_w(px(30.)).truncate().child(title))
                    .children(folder.map(|folder| {
                        div()
                            .flex_initial()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(color(Role::TextMuted))
                            .child(folder)
                    }))
                    .when(changed, |row| {
                        row.child(
                            icon(IconName::TriangleAlert)
                                .size(px(14.))
                                .text_color(color(Role::Notice)),
                        )
                    })
                    .when(unsaved, |row| row.child(unsaved_dot())),
            )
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
