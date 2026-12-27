//! ⌘⇧F: searches the files of the workspaces.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::input::{RopeExt as _, SelectAll};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Selectable as _, Sizable as _, WindowExt as _, h_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Pixels, Role as Accessible, SharedString, Task, WeakEntity, Window, div,
    px,
};
use kotoba_note_core::disk::LineMap;
use kotoba_note_core::search::{FileMatches, Limits, Match, Matcher, Query, Totals};
use kotoba_note_core::session::ViewMode;
use rust_i18n::t;

use crate::commands::{SEARCH_CONTEXT, SearchCase, SearchClose, SearchHere, SearchPattern};
use crate::go_to::{Marked, key_cap, marked};
use crate::theme::{Role, color, editor_font};
use crate::view::AppView;

/// Between two additions to the list while the search goes on.
const PAUSE: Duration = Duration::from_millis(40);

/// A workspace as the panel shows it.
#[derive(Clone)]
struct Folder {
    root: PathBuf,
    name: String,
}

/// A file with something in it.
struct FileRows {
    path: PathBuf,
    label: SharedString,
    lines: Vec<Line>,
}

struct Line {
    found: Match,
    text: Marked,
}

/// A search that goes on in the background until this is dropped.
struct Running {
    cancelled: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

pub struct SearchPanel {
    app: WeakEntity<AppView>,
    state: Entity<CommandState>,
    folders: Vec<Folder>,
    /// The workspace of the file in front.
    here: Option<Folder>,
    only_here: bool,
    case_sensitive: bool,
    regex: bool,
    files: Vec<Arc<FileRows>>,
    /// `None` until the search has been through all files.
    totals: Option<Totals>,
    /// What is wrong with the regular expression.
    wrong: Option<String>,
    running: Option<Running>,
    /// It has just opened: typing is to replace the last query.
    select_query: bool,
}

impl SearchPanel {
    fn new(app: WeakEntity<AppView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            app,
            state: cx.new(|cx| CommandState::new(window, cx)),
            folders: Vec::new(),
            here: None,
            only_here: false,
            case_sensitive: false,
            regex: false,
            files: Vec::new(),
            totals: None,
            wrong: None,
            running: None,
            select_query: false,
        }
    }

    pub fn query(&self, cx: &App) -> SharedString {
        self.state.read(cx).query(cx)
    }

    /// The names of the files with results.
    #[cfg(test)]
    pub fn found_files(&self) -> Vec<String> {
        self.files
            .iter()
            .map(|file| crate::tab::file_name(&file.path))
            .collect()
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.totals = None;
        self.wrong = None;
        cx.notify();
        let query = Query {
            text: self.query(cx).to_string(),
            case_sensitive: self.case_sensitive,
            regex: self.regex,
        };
        if query.text.is_empty() {
            self.files.clear();
            return;
        }
        let matcher = match Matcher::new(&query) {
            Ok(matcher) => matcher,
            Err(reason) => {
                self.files.clear();
                self.wrong = Some(reason);
                return;
            }
        };
        let folders = match &self.here {
            Some(here) if self.only_here => vec![here.clone()],
            _ => self.folders.clone(),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let (sender, found) = async_channel::unbounded();
        let search = {
            let cancelled = cancelled.clone();
            cx.background_spawn(async move {
                let roots: Vec<PathBuf> =
                    folders.iter().map(|folder| folder.root.clone()).collect();
                matcher.search_files(&roots, &Limits::default(), &cancelled, |file| {
                    let _ = sender.try_send(rows(file, &folders));
                })
            })
        };
        let task = cx.spawn(async move |this, cx| {
            // What the last query found stays until there is something new.
            let mut is_first = true;
            while let Ok(file) = found.recv().await {
                let mut files = vec![Arc::new(file)];
                while let Ok(file) = found.try_recv() {
                    files.push(Arc::new(file));
                }
                let added = this.update(cx, |this, cx| {
                    if std::mem::take(&mut is_first) {
                        this.files.clear();
                    }
                    this.files.extend(files);
                    cx.notify();
                });
                if added.is_err() {
                    return;
                }
                cx.background_executor().timer(PAUSE).await;
            }
            let totals = search.await;
            let _ = this.update(cx, |this, cx| {
                if is_first {
                    this.files.clear();
                }
                this.totals = Some(totals);
                cx.notify();
            });
        });
        self.running = Some(Running {
            cancelled,
            _task: task,
        });
    }

    /// Changes how it searches, and searches again.
    fn change(
        &mut self,
        change: impl FnOnce(&mut Self),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(self);
        self.search(cx);
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    fn open(&self, at: IndexPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.get(at.section) else {
            return;
        };
        let Some(line) = file.lines.get(at.row) else {
            return;
        };
        let (app, path, found) = (self.app.clone(), file.path.clone(), line.found.clone());
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| app.open_found(&path, &found, window, cx));
        });
    }

    /// What is shown in place of results.
    fn explanation(&self, is_empty: bool) -> String {
        match (&self.wrong, self.totals) {
            _ if self.folders.is_empty() => t!("search.none"),
            _ if is_empty => t!("search.hint"),
            (Some(reason), _) => t!("search.wrong", reason = reason),
            (None, None) => t!("search.searching"),
            (None, Some(_)) => t!("go_to.nothing"),
        }
        .into_owned()
    }

    fn render_footer(&self, radius: Pixels, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let switch = |name: &'static str, is_on: bool| {
            Button::new(name)
                .ghost()
                .small()
                .selected(is_on)
                .toggled(is_on)
        };
        let context = Some("SearchWorkspaces > Command > Input");
        let count = self.totals.filter(|totals| totals.matches > 0);
        let count = count.map(|totals| match totals.more {
            true => t!(
                "search.more",
                matches = totals.matches,
                files = totals.files
            ),
            false => t!(
                "search.count",
                matches = totals.matches,
                files = totals.files
            ),
        });
        h_flex()
            .h(px(40.))
            .px(px(10.))
            .gap(px(4.))
            .rounded_b(radius)
            .bg(color(Role::SurfaceMuted))
            .border_t_1()
            .border_color(color(Role::Border))
            .text_size(px(12.))
            .text_color(color(Role::TextSecondary))
            .child(
                switch("case", self.case_sensitive)
                    .label("Aa")
                    .accessibility_label(t!("search.case"))
                    .tooltip_with_action(t!("search.case"), &SearchCase, context)
                    .on_click(cx.listener(|this, _, window, cx| this.switch_case(window, cx))),
            )
            .child(
                switch("pattern", self.regex)
                    .label(".*")
                    .accessibility_label(t!("search.pattern"))
                    .tooltip_with_action(t!("search.pattern"), &SearchPattern, context)
                    .on_click(cx.listener(|this, _, window, cx| this.switch_pattern(window, cx))),
            )
            .when_some(self.other_folders(), |row, here| {
                let name = t!("search.here", name = here.name);
                row.child(
                    switch("here", self.only_here)
                        .label(name.clone())
                        .tooltip_with_action(name, &SearchHere, context)
                        .on_click(cx.listener(|this, _, window, cx| this.switch_here(window, cx))),
                )
            })
            .child(div().flex_1())
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(5.))
                    .pr(px(12.))
                    .child(key_cap("↵"))
                    .child(t!("go_to.open").into_owned()),
            )
            .child(
                LiveRegion::new("found", count.unwrap_or_default())
                    .flex_none()
                    .pr(px(6.)),
            )
    }

    /// The workspace of the file in front, if there are others beside it.
    fn other_folders(&self) -> Option<&Folder> {
        self.here.as_ref().filter(|_| self.folders.len() > 1)
    }

    fn switch_case(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(
            |this| this.case_sensitive = !this.case_sensitive,
            window,
            cx,
        );
    }

    fn switch_pattern(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(|this| this.regex = !this.regex, window, cx);
    }

    fn switch_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.other_folders().is_some() {
            self.change(|this| this.only_here = !this.only_here, window, cx);
        }
    }
}

/// `src/app/view.rs` in `web` is shown as "web / src / app / view.rs".
fn rows(file: FileMatches, folders: &[Folder]) -> FileRows {
    let folder = folders.iter().find(|folder| folder.root == file.root);
    let name = folder.map_or("", |folder| &folder.name);
    FileRows {
        path: file.root.join(&file.path),
        label: format!("{name} / {}", file.path.replace('/', " / ")).into(),
        lines: file
            .matches
            .into_iter()
            .map(|found| Line {
                text: Marked {
                    text: found.text.clone().into(),
                    marks: found.ranges.clone(),
                },
                found,
            })
            .collect(),
    }
}

impl Render for SearchPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.select_query) {
            // The field is there for the command once this frame is drawn.
            window.on_next_frame(|window, cx| window.dispatch_action(Box::new(SelectAll), cx));
        }
        let groups = self.files.iter().map(|file| {
            let lines = (0..file.lines.len()).map(|ix| {
                let file = file.clone();
                let line = &file.lines[ix];
                let (number, text) = (line.found.line + 1, line.text.text.clone());
                CommandItem::new()
                    .label(t!("search.line", line = number, text = text))
                    .child(move |_, _| render_line(&file.lines[ix]))
            });
            CommandGroup::new().label(file.label.clone()).items(lines)
        });
        let radius = cx.theme().radius_lg;
        let (panel, searched, confirmed) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let is_empty = self.query(cx).is_empty();
        let explanation = self.explanation(is_empty);

        div()
            .id("search-workspaces")
            .key_context(SEARCH_CONTEXT)
            .role(Accessible::Search)
            .aria_label(t!("search.label"))
            .on_action(cx.listener(|_, _: &SearchClose, window, cx| window.close_dialog(cx)))
            .on_action(cx.listener(|this, _: &SearchCase, window, cx| this.switch_case(window, cx)))
            .on_action(
                cx.listener(|this, _: &SearchPattern, window, cx| this.switch_pattern(window, cx)),
            )
            .on_action(cx.listener(|this, _: &SearchHere, window, cx| this.switch_here(window, cx)))
            .child(
                groups
                    .fold(Command::new(&self.state), Command::group)
                    .filterable(false)
                    .bordered(false)
                    .rounded(radius)
                    .large()
                    .max_h(px(480.))
                    .placeholder(t!("search.label"))
                    .aria_label(t!("search.label"))
                    .empty(move |_, _, _| {
                        div()
                            .p(px(20.))
                            .text_color(color(Role::TextMuted))
                            .child(explanation.clone())
                    })
                    .on_query(move |_, _, cx| {
                        let _ = searched.update(cx, |this, cx| this.search(cx));
                    })
                    .on_confirm(move |at, window, cx| {
                        let _ = confirmed.update(cx, |this, cx| this.open(at, window, cx));
                    })
                    .footer(move |_, _, cx| {
                        let footer = panel.update(cx, |panel, cx| panel.render_footer(radius, cx));
                        div().children(footer.ok())
                    }),
            )
    }
}

fn render_line(line: &Line) -> impl IntoElement + use<> {
    h_flex()
        .w_full()
        .h(px(22.))
        .gap(px(12.))
        .font_family(editor_font().family)
        .text_size(px(12.))
        .child(
            div()
                .flex_none()
                .w(px(44.))
                .text_right()
                .text_color(color(Role::TextSecondary))
                .child((line.found.line + 1).to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(marked(&line.text)),
        )
}

impl AppView {
    pub fn search_workspaces(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let folder = |root: &Path| Folder {
            root: root.to_path_buf(),
            name: self.workspace_name(root),
        };
        let folders = self.roots().iter().map(|root| folder(root)).collect();
        let place = self.active_tab().item.file().or_else(|| {
            let cursor = self.tree_cursor.as_ref()?;
            Some(cursor.root.as_path())
        });
        let here = place.and_then(|path| self.place_of(path));
        let here = here.map(|place| folder(&place.root));

        let app = cx.weak_entity();
        let panel = self
            .search
            .get_or_insert_with(|| cx.new(|cx| SearchPanel::new(app, window, cx)))
            .clone();
        panel.update(cx, |panel, cx| {
            panel.folders = folders;
            panel.here = here;
            panel.only_here &= panel.other_folders().is_some();
            // The files may have changed since.
            panel.search(cx);
            panel.select_query = true;
        });
        let state = panel.read(cx).state.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .w(px(760.))
                .margin_top(px(72.))
                .p_0()
                .close_button(false)
                .child(panel.clone())
        });
        // The dialog takes the focus when it opens; the field gets it after.
        window.defer(cx, move |window, cx| {
            state.update(cx, |state, cx| state.focus(window, cx));
        });
    }

    /// Opens a file with what was found in it selected.
    fn open_found(
        &mut self,
        path: &Path,
        found: &Match,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(path, window, cx);
        self.reveal(path, cx);
        if self.active_tab().mode() == ViewMode::Preview {
            self.set_mode(ViewMode::Edit, window, cx);
        }
        let tab = self.active_tab();
        let Some(editor) = tab.editor().cloned() else {
            return;
        };
        let text = editor.read(cx).text().clone();
        // The search was in the file; the text here may have edits.
        let line = match self.is_unsaved(tab) {
            true => LineMap::new(&tab.file.base.text, &text.to_string()).line(found.line),
            false => found.line,
        };
        let line = line.min(text.lines_len().saturating_sub(1));
        let (start, end) = (text.line_start_offset(line), text.line_end_offset(line));
        let place = match start + found.place.end <= end {
            true => start + found.place.start..start + found.place.end,
            false => start..start,
        };
        editor.update(cx, |editor, cx| editor.set_selected_range(place, cx));
        self.show_line(line, window, cx);
    }
}
