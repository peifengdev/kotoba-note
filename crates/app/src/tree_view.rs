//! The workspaces in the sidebar: how they look and what the mouse does.

use std::ops::Range;
use std::path::PathBuf;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, FontWeight, Role as Accessible, SharedString, WeakEntity, Window, div, px,
    uniform_list,
};
use rust_i18n::t;

use crate::commands::{Open, TREE_CONTEXT};
use crate::icons::{IconName, icon};
use crate::theme::{Role, color};
use crate::tree::Line;
use crate::view::AppView;
use crate::workspaces::{FileKind, Place, Workspace};

const ROW: f32 = 28.;
/// How much further in each folder starts.
const STEP: f32 = 16.;

/// Carried while a workspace is dragged to another place.
#[derive(Clone)]
struct DraggedWorkspace {
    root: PathBuf,
    name: SharedString,
}

impl Render for DraggedWorkspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(6.))
            .bg(color(Role::Surface))
            .border_1()
            .border_color(color(Role::BorderStrong))
            .text_color(color(Role::Text))
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.name.clone())
    }
}

/// How a line looks.
struct Look {
    name: SharedString,
    /// From the left edge.
    indent: f32,
    /// Of a folder: whether it is open.
    open: Option<bool>,
    icon: Option<IconName>,
    /// Ignored by git, or not there.
    dimmed: bool,
    /// From 1, which is a workspace.
    level: usize,
    /// Said after the name.
    remark: Option<SharedString>,
    heading: bool,
    unsaved: bool,
}

impl AppView {
    pub fn render_workspaces(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_focus = self.tree_focus.is_focused(window);
        let lines = self.workspaces.iter();
        let count: usize = lines
            .map(|workspace| 1 + workspace.tree.lines().len())
            .sum();
        v_flex()
            .id("workspaces")
            .key_context(TREE_CONTEXT)
            .track_focus(&self.tree_focus)
            // Only a line takes the focus, not the space around the lines.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .role(Accessible::Tree)
            .aria_label(t!("sidebar.workspaces"))
            .flex_1()
            .min_h(px(120.))
            .child(
                h_flex()
                    .flex_none()
                    .justify_between()
                    .pt(px(16.))
                    .pb(px(4.))
                    .pl(px(10.))
                    .pr(px(4.))
                    .text_size(px(11.))
                    .text_color(color(Role::TextMuted))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(t!("sidebar.workspaces").into_owned()),
                    )
                    .child(
                        Button::new("add-folder")
                            .ghost()
                            .xsmall()
                            .icon(icon(IconName::FolderPlus).text_color(color(Role::TextMuted)))
                            .accessibility_label(t!("sidebar.add_folder"))
                            .tooltip_with_action(t!("sidebar.add_folder"), &Open, None)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.ask_to_open(window, cx)),
                            ),
                    ),
            )
            .when(count == 0, |list| {
                list.child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .text_color(color(Role::TextMuted))
                        .child(t!("sidebar.no_workspaces").into_owned()),
                )
            })
            .child(
                uniform_list(
                    "tree",
                    count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        this.render_lines(range, has_focus, cx)
                    }),
                )
                .track_scroll(&self.tree_scroll)
                .flex_1(),
            )
    }

    fn render_lines(
        &self,
        range: Range<usize>,
        has_focus: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::with_capacity(range.len());
        let mut at = 0;
        for (ix, workspace) in self.workspaces.iter().enumerate() {
            let lines = workspace.tree.lines();
            if at < range.end && range.start <= at + lines.len() {
                if range.contains(&at) {
                    rows.push(self.render_workspace(at, ix, workspace, has_focus, cx));
                }
                for (below, line) in lines.iter().enumerate() {
                    if range.contains(&(at + 1 + below)) {
                        rows.push(self.render_line(
                            at + 1 + below,
                            workspace,
                            *line,
                            has_focus,
                            cx,
                        ));
                    }
                }
            }
            at += 1 + lines.len();
        }
        rows
    }

    fn render_workspace(
        &self,
        row: usize,
        ix: usize,
        workspace: &Workspace,
        has_focus: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let root = workspace.root.clone();
        let open = workspace.tree.expanded.contains("") && !workspace.missing;
        let name: SharedString = self.workspace_name(&root).into();
        let look = Look {
            level: 1,
            name: name.clone(),
            indent: 8.,
            open: Some(open),
            icon: None,
            dimmed: workspace.missing,
            remark: workspace
                .missing
                .then(|| t!("sidebar.missing").into_owned().into()),
            heading: true,
            unsaved: !open && self.unsaved.iter().any(|file| file.starts_with(&root)),
        };
        let place = Place {
            root: root.clone(),
            relative: String::new(),
        };
        let dragged = DraggedWorkspace { root, name };
        self.render_row(row, place, look, has_focus, cx)
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .drag_over::<DraggedWorkspace>(|row, _, _, _| row.bg(color(Role::Selected)))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedWorkspace, window, cx| {
                    this.move_workspace(&dragged.root, ix, window, cx)
                }),
            )
            .context_menu({
                let menu = self.line_menu(row, cx);
                move |popup, window, cx| menu(popup, window, cx)
            })
            .into_any_element()
    }

    fn render_line(
        &self,
        row: usize,
        workspace: &Workspace,
        line: Line,
        has_focus: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = line.entry;
        let open = entry
            .is_dir
            .then(|| workspace.tree.expanded.contains(&entry.relative));
        let path = workspace.root.join(&entry.relative);
        let look = Look {
            name: entry.name.clone().into(),
            // A file has no arrow, and lines up with the icons of folders.
            level: line.depth + 2,
            indent: 26. + STEP * line.depth as f32 + if entry.is_dir { 0. } else { 20. },
            open,
            icon: Some(match open {
                Some(true) => IconName::FolderOpen,
                Some(false) => IconName::Folder,
                None => IconName::File,
            }),
            dimmed: entry.ignored,
            remark: None,
            heading: false,
            unsaved: match open {
                Some(true) => false,
                Some(false) => self.unsaved.iter().any(|file| file.starts_with(&path)),
                None => self.unsaved.contains(&path),
            },
        };
        let place = Place {
            root: workspace.root.clone(),
            relative: entry.relative.clone(),
        };
        self.render_row(row, place, look, has_focus, cx)
            .context_menu({
                let menu = self.line_menu(row, cx);
                move |popup, window, cx| menu(popup, window, cx)
            })
            .into_any_element()
    }

    fn render_row(
        &self,
        row: usize,
        place: Place,
        look: Look,
        has_focus: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let active = look.open.is_none() && self.active_tab().is_file(&place.path());
        let selected = has_focus && self.tree_cursor.as_ref() == Some(&place);
        let text = if look.dimmed {
            Role::TextMuted
        } else if look.heading || active {
            Role::Text
        } else {
            Role::TextSecondary
        };
        let mut label = look.name.to_string();
        if let Some(remark) = &look.remark {
            label = format!("{label}, {remark}");
        }
        if look.unsaved {
            label = format!("{label}, {}", t!("tabs.unsaved"));
        }
        h_flex()
            .id(("line", row))
            .role(Accessible::TreeItem)
            .aria_label(label)
            .aria_selected(active)
            .aria_level(look.level)
            .when_some(look.open, |row, open| row.aria_expanded(open))
            .h(px(ROW))
            .w_full()
            .pl(px(look.indent - 1.))
            .pr(px(7.))
            .gap(px(6.))
            .rounded(px(6.))
            // Always there, so that the text does not move with the ring.
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer()
            .text_color(color(text))
            .when(active, |row| row.bg(color(Role::Selected)))
            .when(!active, |row| row.hover(|row| row.bg(color(Role::Hover))))
            .when(selected, |row| {
                row.border_color(color(Role::Indigo))
                    .aria_active_descendant()
            })
            .when_some(look.open, |row, open| {
                row.child(
                    icon(match open {
                        true => IconName::ChevronDown,
                        false => IconName::ChevronRight,
                    })
                    .size(px(14.)),
                )
            })
            .when_some(look.icon, |row, name| row.child(icon(name)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    // Not on the row, which passes it on to its menu.
                    .when(look.heading || active, |name| {
                        name.font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(look.name),
            )
            .children(
                look.remark
                    .map(|remark| div().flex_none().text_size(px(12.)).child(remark)),
            )
            .when(look.unsaved, |row| row.child(unsaved_dot()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.tree_focus.focus(window, cx);
                this.activate_place(&place, window, cx);
            }))
    }

    /// The context menu of a line. The line is looked up when the menu opens.
    fn line_menu(
        &self,
        row: usize,
        cx: &mut Context<Self>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let view = cx.weak_entity();
        move |menu, _, cx| {
            let Some(app) = view.upgrade() else {
                return menu;
            };
            let app = app.read(cx);
            let Some(place) = app.places().into_iter().nth(row) else {
                return menu;
            };
            let is_folder = app.folder_state(&place).is_some();
            let show_ignored = app.shows_ignored(&place.root);
            let listed = app.is_listed(&place.path());
            let item = |label: String, act: Act| action_item(&view, &place, label, act);
            let menu = menu
                .when(!is_folder, |menu| {
                    menu.item(item(
                        t!("sidebar.open_note").into_owned(),
                        |this, place, window, cx| this.activate_place(place, window, cx),
                    ))
                    .separator()
                })
                .item(item(
                    t!("tree.new_file").into_owned(),
                    |this, place, window, cx| this.ask_for_new(FileKind::File, place, window, cx),
                ))
                .item(item(
                    t!("tree.new_folder").into_owned(),
                    |this, place, window, cx| this.ask_for_new(FileKind::Folder, place, window, cx),
                ))
                .separator()
                .item(item(t!("tree.reveal").into_owned(), |_, place, _, cx| {
                    cx.reveal_path(&place.path())
                }))
                .item(item(
                    t!("tree.copy_path").into_owned(),
                    |this, place, _, cx| this.copy_path(&place.path(), cx),
                ))
                .when(!is_folder, |menu| {
                    menu.item(
                        item(
                            t!("tree.keep_in_notes").into_owned(),
                            |this, place, _, cx| this.toggle_listed(&place.path(), cx),
                        )
                        .checked(listed),
                    )
                })
                .separator();
            if place.is_workspace() {
                menu.item(
                    item(
                        t!("tree.show_ignored").into_owned(),
                        |this, place, _, cx| this.toggle_ignored(&place.root, cx),
                    )
                    .checked(show_ignored),
                )
                .item(item(
                    t!("tree.remove").into_owned(),
                    |this, place, window, cx| this.remove_workspace(&place.root, window, cx),
                ))
            } else {
                menu.item(item(
                    t!("tree.rename").into_owned(),
                    |this, place, window, cx| this.ask_to_rename(place, window, cx),
                ))
                .item(item(
                    t!("tree.trash").into_owned(),
                    |this, place, window, cx| this.ask_to_trash(place, window, cx),
                ))
            }
        }
    }
}

type Act = fn(&mut AppView, &Place, &mut Window, &mut Context<AppView>);

fn action_item(
    view: &WeakEntity<AppView>,
    place: &Place,
    label: String,
    act: Act,
) -> PopupMenuItem {
    let (view, place) = (view.clone(), place.clone());
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| {
            this.tree_cursor = Some(place.clone());
            act(this, &place, window, cx)
        });
    })
}

/// The mark of edits that are not in the file yet.
pub fn unsaved_dot() -> gpui_kit::Div {
    div()
        .flex_none()
        .size(px(7.))
        .rounded_full()
        .bg(color(Role::Accent))
}
