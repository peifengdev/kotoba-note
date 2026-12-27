//! ⌘P: finds a note by its title or a file by its name.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, Sizable as _, WindowExt as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FontWeight, HighlightStyle, Pixels, Role as Accessible,
    SharedString, StyledText, Task, WeakEntity, Window, div, px,
};
use jiff::ZonedDateTime;
use kotoba_note_core::fuzzy;
use kotoba_note_core::notes::{Age, NoteId};
use rust_i18n::t;

use crate::commands::{GO_TO_CONTEXT, GoToClose, GoToNewNote};
use crate::icons::{IconName, icon};
use crate::language;
use crate::tab::display_title;
use crate::theme::{Role, color};
use crate::view::AppView;

const MOST_NOTES: usize = 20;
const MOST_FILES: usize = 60;
/// Shown before anything is typed.
const RECENT_NOTES: usize = 8;

/// What is searched, as it was when the panel opened or a list arrived.
#[derive(Clone, Default)]
pub struct Sources {
    /// The last edited first.
    pub notes: Arc<Vec<NoteSource>>,
    pub workspaces: Vec<WorkspaceSource>,
    /// Workspace and file of the open tabs.
    pub open: Vec<(usize, String)>,
}

pub struct NoteSource {
    pub id: NoteId,
    pub title: SharedString,
    pub detail: SharedString,
}

#[derive(Clone)]
pub struct WorkspaceSource {
    pub root: PathBuf,
    pub name: String,
    pub files: Arc<Vec<String>>,
}

/// A text with the parts that match.
#[derive(Clone, Debug, Default, PartialEq)]
struct Marked {
    text: SharedString,
    marks: Vec<Range<usize>>,
}

#[derive(Clone)]
struct NoteHit {
    id: NoteId,
    title: Marked,
    detail: SharedString,
}

#[derive(Clone)]
struct FileHit {
    path: PathBuf,
    name: Marked,
    folder: Marked,
}

#[derive(Clone, Default)]
struct Found {
    notes: Vec<NoteHit>,
    files: Vec<FileHit>,
    /// Counts what is not shown too.
    count: usize,
}

pub struct GoTo {
    app: WeakEntity<AppView>,
    pub state: Entity<CommandState>,
    sources: Sources,
    found: Found,
    /// Dropping it gives up on an older query.
    _search: Option<Task<()>>,
}

impl GoTo {
    fn new(
        app: WeakEntity<AppView>,
        sources: Sources,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            app,
            state: cx.new(|cx| CommandState::new(window, cx)),
            found: recent(&sources),
            sources,
            _search: None,
        }
    }

    pub fn set_sources(&mut self, sources: Sources, cx: &mut Context<Self>) {
        self.sources = sources;
        self.search(cx);
    }

    fn query(&self, cx: &App) -> String {
        self.state.read(cx).query(cx).trim().to_owned()
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        if query.is_empty() {
            self._search = None;
            self.found = recent(&self.sources);
            cx.notify();
            return;
        }
        let sources = self.sources.clone();
        self._search = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { find(&query, &sources) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.found = found;
                cx.notify();
            });
        }));
    }

    fn open(&self, at: IndexPath, window: &mut Window, cx: &mut Context<Self>) {
        // A group without results is not there, so the files may come first.
        let in_notes = at.section == 0 && !self.found.notes.is_empty();
        let app = self.app.clone();
        window.close_dialog(cx);
        if in_notes {
            let Some(note) = self.found.notes.get(at.row) else {
                return;
            };
            let id = note.id.clone();
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| app.open_note(&id, window, cx));
            });
        } else if let Some(file) = self.found.files.get(at.row) {
            let path = file.path.clone();
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| {
                    app.open_file(&path, window, cx);
                    app.reveal(&path, cx);
                });
            });
        }
    }

    fn new_note(&self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.query(cx);
        let app = self.app.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| app.new_note_titled(&title, window, cx));
        });
    }

    fn render_footer(&self, query: &str, radius: Pixels) -> impl IntoElement + use<> {
        let hint = |key: &'static str, label: String| {
            h_flex()
                .flex_none()
                .gap(px(5.))
                .child(key_cap(key))
                .child(label)
        };
        let new_note = if query.is_empty() {
            t!("note.new").into_owned()
        } else {
            t!("go_to.new_note", title = query).into_owned()
        };
        let count = match self.found.count {
            1 => t!("go_to.one_result"),
            count => t!("go_to.results", count = count),
        };
        h_flex()
            .h(px(36.))
            .px(px(16.))
            .gap(px(18.))
            .rounded_b(radius)
            .bg(color(Role::SurfaceMuted))
            .border_t_1()
            .border_color(color(Role::Border))
            .text_size(px(12.))
            .text_color(color(Role::TextSecondary))
            .child(hint("↑↓", t!("go_to.move").into_owned()))
            .child(hint("↵", t!("go_to.open").into_owned()))
            .child(
                h_flex()
                    .min_w_0()
                    .gap(px(5.))
                    .child(key_cap("⌘↵"))
                    .child(div().truncate().child(new_note)),
            )
            .child(div().flex_1())
            .when(!query.is_empty(), |row| {
                row.child(div().flex_none().child(count.into_owned()))
            })
    }
}

impl Render for GoTo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notes = self.found.notes.iter().cloned().map(|note| {
            CommandItem::new()
                .label(note.title.text.clone())
                .child(move |_, _| {
                    row(IconName::Pencil, true, &note.title)
                        .child(detail().child(note.detail.clone()))
                })
        });
        let files = self.found.files.iter().cloned().map(|file| {
            CommandItem::new()
                .label(file.name.text.clone())
                .child(move |_, _| {
                    row(IconName::File, false, &file.name)
                        .child(detail().child(marked(&file.folder)))
                })
        });
        let group =
            |label: String, items: Vec<CommandItem>| CommandGroup::new().label(label).items(items);
        let notes = group(t!("sidebar.notes").into_owned(), notes.collect());
        let files = group(t!("go_to.files").into_owned(), files.collect());
        // The panel fills the dialog, so its corners are the dialog's.
        let radius = cx.theme().radius_lg;
        let footer = cx.weak_entity();
        let (searched, confirmed) = (cx.weak_entity(), cx.weak_entity());

        div()
            .id("go-to")
            .key_context(GO_TO_CONTEXT)
            .role(Accessible::Search)
            .aria_label(t!("go_to.label"))
            .on_action(cx.listener(|_, _: &GoToClose, window, cx| window.close_dialog(cx)))
            .on_action(cx.listener(|this, _: &GoToNewNote, window, cx| this.new_note(window, cx)))
            .child(
                Command::new(&self.state)
                    .filterable(false)
                    .bordered(false)
                    .rounded(radius)
                    .large()
                    .max_h(px(420.))
                    .placeholder(t!("go_to.label"))
                    .when(!self.found.notes.is_empty(), |list| list.group(notes))
                    .when(!self.found.files.is_empty(), |list| list.group(files))
                    .empty(|_, _, _| {
                        div()
                            .p(px(20.))
                            .text_color(color(Role::TextMuted))
                            .child(t!("go_to.nothing").into_owned())
                    })
                    .on_query(move |_, _, cx| {
                        let _ = searched.update(cx, |this, cx| this.search(cx));
                    })
                    .on_confirm(move |at, window, cx| {
                        let _ = confirmed.update(cx, |this, cx| this.open(at, window, cx));
                    })
                    .footer(move |state, _, cx| {
                        let query = state.query(cx);
                        let panel = footer.upgrade();
                        div().children(
                            panel.map(|panel| panel.read(cx).render_footer(query.trim(), radius)),
                        )
                    }),
            )
    }
}

fn row(name: IconName, note: bool, title: &Marked) -> Div {
    h_flex()
        .h(px(28.))
        .w_full()
        .gap(px(10.))
        .child(icon(name).text_color(color(if note {
            Role::Accent
        } else {
            Role::TextSecondary
        })))
        .child(
            div()
                .flex_initial()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(marked(title)),
        )
}

fn detail() -> Div {
    div()
        .flex_1()
        .min_w(px(60.))
        .truncate()
        .text_size(px(12.))
        .text_color(color(Role::TextSecondary))
}

fn key_cap(key: &'static str) -> Div {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(color(Role::BorderStrong))
        .text_size(px(11.))
        .child(key)
}

fn marked(text: &Marked) -> StyledText {
    let style = HighlightStyle {
        color: Some(color(Role::MatchText).into()),
        background_color: Some(color(Role::MatchGround).into()),
        ..Default::default()
    };
    let marks = text.marks.iter().map(|mark| (mark.clone(), style));
    StyledText::new(text.text.clone()).with_highlights(marks)
}

impl AppView {
    pub fn go_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let (app, sources) = (cx.weak_entity(), self.sources());
        let panel = cx.new(|cx| GoTo::new(app, sources, window, cx));
        self.go_to = panel.downgrade();
        self.index_files(cx);
        let state = panel.read(cx).state.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .w(px(620.))
                .margin_top(px(96.))
                .p_0()
                .close_button(false)
                .child(panel.clone())
        });
        // The dialog takes the focus when it opens; the field gets it after.
        window.defer(cx, move |window, cx| {
            state.update(cx, |state, cx| state.focus(window, cx));
        });
    }

    /// A list of files has arrived.
    pub fn refresh_go_to(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.go_to.upgrade() {
            let sources = self.sources();
            panel.update(cx, |panel, cx| panel.set_sources(sources, cx));
        }
    }

    fn sources(&self) -> Sources {
        let now = ZonedDateTime::now();
        let notes = self.list.iter().flatten().map(|note| {
            // An open note may have changed since it was last written.
            let open = self.tabs.iter().find(|tab| tab.is_note(&note.id));
            NoteSource {
                id: note.id.clone(),
                title: match open {
                    Some(tab) => tab.display_title(),
                    None => display_title(note.title.as_deref()),
                },
                detail: format!(
                    "{} · {}",
                    language::age(Age::of(note.edited, &now)),
                    language::length(note.length)
                )
                .into(),
            }
        });
        let workspaces = self.workspaces.iter().map(|workspace| WorkspaceSource {
            root: workspace.root.clone(),
            name: self.workspace_name(&workspace.root),
            files: workspace.index.clone().unwrap_or_default(),
        });
        let open = self.tabs.iter().filter_map(|tab| {
            let place = self.place_of(tab.item.file()?)?;
            let ix = self
                .workspaces
                .iter()
                .position(|workspace| workspace.root == place.root)?;
            Some((ix, place.relative))
        });
        Sources {
            notes: Arc::new(notes.collect()),
            workspaces: workspaces.collect(),
            open: open.collect(),
        }
    }
}

/// The last edited notes and the open files.
fn recent(sources: &Sources) -> Found {
    let notes = sources.notes.iter().take(RECENT_NOTES);
    let files = sources.open.iter();
    Found {
        notes: notes.map(|note| note_hit(note, &[])).collect(),
        files: files
            .map(|(ix, relative)| file_hit(&sources.workspaces[*ix], relative, &[]))
            .collect(),
        count: 0,
    }
}

fn find(query: &str, sources: &Sources) -> Found {
    let mut notes: Vec<_> = sources
        .notes
        .iter()
        .filter_map(|note| Some((fuzzy::matches(query, &note.title)?, note)))
        .collect();
    // Of two equal ones the last edited stays first.
    notes.sort_by_key(|(found, _)| std::cmp::Reverse(found.score));

    let mut files: Vec<_> = sources
        .workspaces
        .iter()
        .flat_map(|workspace| {
            let files = workspace.files.iter();
            files.filter_map(move |file| Some((fuzzy::matches_path(query, file)?, workspace, file)))
        })
        .collect();
    files.sort_by_key(|(found, _, file)| (std::cmp::Reverse(found.score), file.len()));

    Found {
        count: notes.len() + files.len(),
        notes: notes
            .into_iter()
            .take(MOST_NOTES)
            .map(|(found, note)| note_hit(note, &found.positions))
            .collect(),
        files: files
            .into_iter()
            .take(MOST_FILES)
            .map(|(found, workspace, file)| file_hit(workspace, file, &found.positions))
            .collect(),
    }
}

fn note_hit(note: &NoteSource, positions: &[usize]) -> NoteHit {
    NoteHit {
        id: note.id.clone(),
        title: Marked {
            text: note.title.clone(),
            marks: ranges(&note.title, positions.iter().copied()),
        },
        detail: note.detail.clone(),
    }
}

/// `src/app/view.rs` in `web` is shown as "view.rs" and "web / src / app".
fn file_hit(workspace: &WorkspaceSource, relative: &str, positions: &[usize]) -> FileHit {
    const BETWEEN: &str = " / ";
    let start = relative.rfind('/').map_or(0, |at| at + 1);
    let (above, name) = relative.split_at(start);
    let mut folder = workspace.name.clone();
    let mut folder_positions = Vec::new();
    let mut offset = 0;
    for part in above.split_terminator('/') {
        folder.push_str(BETWEEN);
        let of_part = offset..offset + part.len();
        let of_part = positions.iter().filter(|at| of_part.contains(at));
        folder_positions.extend(of_part.map(|at| at - offset + folder.len()));
        folder.push_str(part);
        offset += part.len() + 1;
    }
    let in_name = positions.iter().filter_map(|at| at.checked_sub(start));
    FileHit {
        path: workspace.root.join(relative),
        name: Marked {
            marks: ranges(name, in_name),
            text: name.to_owned().into(),
        },
        folder: Marked {
            marks: ranges(&folder, folder_positions.into_iter()),
            text: folder.into(),
        },
    }
}

/// Joins the characters that start at these places where they are neighbours.
fn ranges(text: &str, positions: impl Iterator<Item = usize>) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for start in positions {
        let Some(character) = text.get(start..).and_then(|rest| rest.chars().next()) else {
            continue;
        };
        let end = start + character.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources() -> Sources {
        let note = |title: &str| NoteSource {
            id: NoteId::from_name(title).unwrap(),
            title: title.to_owned().into(),
            detail: SharedString::default(),
        };
        let workspace = |name: &str, files: &[&str]| WorkspaceSource {
            root: PathBuf::from("/work").join(name),
            name: name.to_owned(),
            files: Arc::new(files.iter().map(|file| file.to_string()).collect()),
        };
        Sources {
            notes: Arc::new(vec![note("Groceries"), note("Trip plan")]),
            workspaces: vec![
                workspace("web", &["PLAN.md", "src/app/view.rs"]),
                workspace("field-guide", &["docs/plan.md"]),
            ],
            open: vec![(1, "docs/plan.md".to_owned())],
        }
    }

    fn marks(text: &Marked) -> Vec<&str> {
        let marks = text.marks.iter();
        marks.map(|mark| &text.text[mark.clone()]).collect()
    }

    #[test]
    fn finds_notes_and_files_and_marks_what_matches() {
        let found = find("plan", &sources());
        assert_eq!(found.count, 3);
        assert_eq!(marks(&found.notes[0].title), ["plan"]);
        assert_eq!(found.files[0].path, PathBuf::from("/work/web/PLAN.md"));
        assert_eq!(marks(&found.files[0].name), ["PLAN"]);
        assert_eq!(found.files[1].folder.text, "field-guide / docs");
    }

    #[test]
    fn marks_the_folder_where_the_folder_matches() {
        let found = find("appview", &sources());
        assert_eq!(found.files[0].folder.text, "web / src / app");
        assert_eq!(marks(&found.files[0].folder), ["app"]);
        assert_eq!(marks(&found.files[0].name), ["view"]);
    }

    #[test]
    fn offers_recent_notes_and_open_files_before_anything_is_typed() {
        let found = recent(&sources());
        assert_eq!(found.notes.len(), 2);
        assert_eq!(
            found.files[0].path,
            PathBuf::from("/work/field-guide/docs/plan.md")
        );
    }

    #[test]
    fn characters_of_more_than_one_byte_are_marked_whole() {
        assert_eq!(ranges("日本語", [0, 3].into_iter()), vec![0..6]);
        assert_eq!(ranges("日本語", [0, 6].into_iter()), [0..3, 6..9]);
    }
}
