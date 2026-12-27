//! The workspaces: adding and removing folders, reading them for the tree,
//! following what other programs do in them, and the file actions.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Context, Entity, FocusHandle, PathPromptOptions, ScrollStrategy, SharedString,
    Subscription, Window, div, px,
};
use kotoba_note_core::watch::{Change, Root, WatchOptions, Watcher};
use kotoba_note_core::{Error, Item, config, files, move_to_trash, moved};
use rust_i18n::t;

use crate::documents::{notify_failure, set_language};
use crate::tab::{Tab, file_name};
use crate::theme::{Role, color};
use crate::tree::{Tree, parent};
use crate::view::AppView;

/// Go to offers at most this many files of one workspace.
const MOST_FILES: usize = 50_000;

pub struct Workspace {
    pub root: PathBuf,
    pub tree: Tree,
    /// The folder is not there, for example on a disk that is not connected.
    pub missing: bool,
    /// Folders to read next, while others are being read.
    waiting: BTreeSet<String>,
    reading: bool,
    /// Every file, for Go to. `None` until it is asked for.
    pub index: Option<Arc<Vec<String>>>,
    /// Something changed since the index was made.
    index_is_old: bool,
    indexing: bool,
}

impl Workspace {
    fn new(root: PathBuf, expanded: Vec<String>) -> Self {
        Self {
            root,
            tree: Tree::new(expanded),
            missing: false,
            waiting: BTreeSet::new(),
            reading: false,
            index: None,
            index_is_old: false,
            indexing: false,
        }
    }
}

/// A line of the tree: a workspace, or something in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub root: PathBuf,
    /// Empty for the workspace itself.
    pub relative: String,
}

impl Place {
    pub fn is_workspace(&self) -> bool {
        self.relative.is_empty()
    }

    pub fn path(&self) -> PathBuf {
        if self.is_workspace() {
            self.root.clone()
        } else {
            self.root.join(&self.relative)
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum FileKind {
    File,
    Folder,
}

impl AppView {
    /// Takes over the workspaces of the config, and starts watching.
    pub fn start_workspaces(
        &mut self,
        roots: Vec<PathBuf>,
        mut expanded: std::collections::BTreeMap<PathBuf, Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for root in roots {
            if self.workspaces.iter().all(|known| known.root != root) {
                let expanded = expanded.remove(&root).unwrap_or_default();
                self.workspaces.push(Workspace::new(root, expanded));
            }
        }
        for root in self.roots() {
            // The open folders in it follow from what is found.
            self.read_folders(&root, [String::new()], cx);
        }

        let (wanted, requests) = async_channel::unbounded::<Vec<Root>>();
        let (sender, changes) = async_channel::unbounded::<Change>();
        self.watch_requests = Some(wanted);
        cx.background_spawn(async move {
            let on_change = {
                let sender = sender.clone();
                move |change| {
                    let _ = sender.try_send(change);
                }
            };
            // Without watching, the files are still looked at whenever the
            // window comes to the front.
            let Ok(mut watcher) = Watcher::new(WatchOptions::default(), on_change) else {
                return;
            };
            while let Ok(roots) = requests.recv().await {
                let before = watcher.roots();
                watcher.set(roots);
                // What changed between reading a folder and watching it.
                for root in watcher.roots() {
                    if !before.contains(&root) {
                        let _ = sender.try_send(Change {
                            root: root.path,
                            paths: Vec::new(),
                            overflow: true,
                        });
                    }
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(change) = changes.recv().await {
                let followed = this.update_in(cx, |this, window, cx| {
                    this.files_changed(change, window, cx);
                });
                if followed.is_err() {
                    return;
                }
            }
        })
        .detach();
        self.watch();

        // The edits of files whose tabs are closed count for the dots too.
        let cache = self.cache.clone();
        cx.spawn(async move |this, cx| {
            let edited = cx.background_spawn(async move { cache.files() }).await;
            let _ = this.update(cx, |this, cx| {
                for path in edited {
                    // Saved or discarded in the meantime.
                    if this.cache.contains(&path) {
                        this.mark_unsaved(&path, true);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        let workspaces = self.workspaces.iter();
        workspaces.map(|workspace| workspace.root.clone()).collect()
    }

    fn workspace_mut(&mut self, root: &Path) -> Option<&mut Workspace> {
        self.workspaces
            .iter_mut()
            .find(|workspace| workspace.root == root)
    }

    /// The workspace a file is in: the closest one, when one is in another.
    pub fn place_of(&self, path: &Path) -> Option<Place> {
        let workspaces = self.workspaces.iter();
        workspaces
            .filter_map(|workspace| {
                Some(Place {
                    root: workspace.root.clone(),
                    relative: files::relative_to(&workspace.root, path)?,
                })
            })
            .max_by_key(|place| place.root.components().count())
    }

    /// What a workspace is called: its folder's name, with the folder above
    /// when two have the same.
    pub fn workspace_name(&self, root: &Path) -> String {
        let name = file_name(root);
        let same = |other: &&Workspace| other.root != root && file_name(&other.root) == name;
        match root.parent() {
            Some(above) if self.workspaces.iter().any(|other| same(&other)) => {
                format!("{}/{name}", file_name(above))
            }
            _ => name,
        }
    }

    // Adding, removing and ordering

    /// Asks for a folder to add, or a file to open.
    pub fn ask_to_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await {
                let _ = this.update_in(cx, |this, window, cx| this.open_paths(&paths, window, cx));
            }
        })
        .detach();
    }

    /// Adds folders and opens files, wherever they come from.
    pub fn open_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            // One spelling for each file, so that it is not opened twice.
            match std::fs::canonicalize(path) {
                Ok(path) if path.is_dir() => self.add_workspace(path, window, cx),
                Ok(path) => self.open_by_itself(&path, window, cx),
                Err(error) => {
                    let error = Error::Io {
                        path: path.clone(),
                        source: error,
                    };
                    notify_failure("file.failed", &error, window, cx);
                }
            }
        }
    }

    /// Opens a file that was not chosen in the app. It joins the Notes list,
    /// which keeps it in sight when it is in no workspace.
    fn open_by_itself(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.notes.id_of(path) {
            self.open(Item::Note(id), window, cx);
            return;
        }
        self.open_file(path, window, cx);
        if !self.active_tab().is_unreadable() {
            self.list_file(path, cx);
        }
    }

    fn add_workspace(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.hidden = false;
        if self.workspace_mut(&root).is_none() {
            self.workspaces
                .push(Workspace::new(root.clone(), Vec::new()));
            self.workspaces_changed(window, cx);
        }
        self.set_open(&root, "", true, cx);
        self.select_place(
            Place {
                root,
                relative: String::new(),
            },
            cx,
        );
    }

    /// Takes a folder off the list. Nothing happens to the folder.
    pub fn remove_workspace(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.workspaces.iter().position(|known| known.root == root) else {
            return;
        };
        self.workspaces.remove(ix);
        if self
            .tree_cursor
            .as_ref()
            .is_some_and(|place| place.root == root)
        {
            let next = self.workspaces.get(ix).or(self.workspaces.last());
            self.tree_cursor = next.map(|workspace| Place {
                root: workspace.root.clone(),
                relative: String::new(),
            });
        }
        self.workspaces_changed(window, cx);
    }

    pub fn move_workspace(
        &mut self,
        root: &Path,
        to: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.workspaces.iter().position(|known| known.root == root) else {
            return;
        };
        if to >= self.workspaces.len() || from == to {
            return;
        }
        let workspace = self.workspaces.remove(from);
        self.workspaces.insert(to, workspace);
        self.workspaces_changed(window, cx);
    }

    /// Moves the workspace of the selected line up or down.
    pub fn move_selected_workspace(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.tree_cursor.clone() else {
            return;
        };
        let at = self
            .workspaces
            .iter()
            .position(|known| known.root == place.root);
        let to = match (at, down) {
            (Some(at), true) => at + 1,
            (Some(at), false) if at > 0 => at - 1,
            _ => return,
        };
        self.move_workspace(&place.root, to, window, cx);
        self.show_tree_cursor();
    }

    fn workspaces_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = config::save_workspaces(&self.config_path, &self.roots()) {
            notify_failure("workspace.failed", &error, window, cx);
        }
        self.watch();
        self.session_changed();
        cx.notify();
    }

    // Reading folders

    /// Reads folders of a workspace in the background, one batch at a time, so
    /// that an older answer never replaces a newer one.
    fn read_folders(
        &mut self,
        root: &Path,
        folders: impl IntoIterator<Item = String>,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspace_mut(root) else {
            return;
        };
        workspace.waiting.extend(folders);
        if workspace.reading || workspace.waiting.is_empty() {
            return;
        }
        workspace.reading = true;
        let folders = std::mem::take(&mut workspace.waiting);
        let show_ignored = workspace.tree.show_ignored;
        let root = root.to_path_buf();
        cx.spawn(async move |this, cx| {
            let read = {
                let root = root.clone();
                async move {
                    let folders = folders.into_iter();
                    folders
                        .map(|folder| {
                            let entries = files::list(&root, &folder, show_ignored).ok();
                            (folder, entries)
                        })
                        .collect::<Vec<_>>()
                }
            };
            let found = cx.background_spawn(read).await;
            let _ = this.update(cx, |this, cx| {
                let Some(workspace) = this.workspace_mut(&root) else {
                    return;
                };
                workspace.reading = false;
                let mut unread = Vec::new();
                for (folder, entries) in found {
                    if folder.is_empty() {
                        workspace.missing = entries.is_none();
                    }
                    match entries {
                        // Closed while it was being read.
                        Some(_) if !workspace.tree.expanded.contains(&folder) => {}
                        Some(entries) => unread.extend(workspace.tree.fill(folder, entries)),
                        // A disk that comes back is as it was.
                        None if folder.is_empty() => workspace.tree.forget_all(),
                        None => workspace.tree.remove(&folder),
                    }
                }
                this.read_folders(&root, unread, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens or closes a folder in the tree.
    pub fn set_open(&mut self, root: &Path, folder: &str, open: bool, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace_mut(root) else {
            return;
        };
        if open {
            workspace.tree.expanded.insert(folder.to_owned());
            self.read_folders(root, [folder.to_owned()], cx);
        } else {
            workspace.tree.collapse(folder);
        }
        self.session_changed();
        cx.notify();
    }

    pub fn shows_ignored(&self, root: &Path) -> bool {
        let mut workspaces = self.workspaces.iter();
        workspaces.any(|workspace| workspace.root == root && workspace.tree.show_ignored)
    }

    pub fn toggle_ignored(&mut self, root: &Path, cx: &mut Context<Self>) {
        if let Some(workspace) = self.workspace_mut(root) {
            workspace.tree.show_ignored = !workspace.tree.show_ignored;
            self.read_again(root, cx);
        }
    }

    /// Reads everything that is shown of a workspace once more, and whether
    /// it is there.
    fn read_again(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspace_mut(root) else {
            return;
        };
        let mut folders: Vec<String> = workspace.tree.read_folders().cloned().collect();
        folders.push(String::new());
        self.read_folders(root, folders, cx);
    }

    // Following the disk

    /// Tells the watcher what to watch: the workspaces, and the folders of
    /// open files that are in none.
    pub fn watch(&self) {
        let Some(requests) = &self.watch_requests else {
            return;
        };
        let mut roots: Vec<Root> = self
            .roots()
            .into_iter()
            .map(|path| Root { path, deep: true })
            .collect();
        for path in self.tabs.iter().filter_map(|tab| tab.item.file()) {
            if self.place_of(path).is_none()
                && let Some(folder) = path.parent()
            {
                let root = Root {
                    path: folder.to_path_buf(),
                    deep: false,
                };
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
        let _ = requests.try_send(roots);
    }

    /// The window has come to the front. Looks for what the watcher could not
    /// see, such as a disk that was connected.
    pub fn look_at_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watch();
        for root in self.roots() {
            self.read_again(&root, cx);
        }
        self.check_files(|_| true, window, cx);
    }

    fn files_changed(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        for root in self.roots() {
            let changed: Vec<&PathBuf> = change
                .paths
                .iter()
                .filter(|path| path.starts_with(&root))
                .collect();
            if changed.is_empty() && !(change.overflow && root.starts_with(&change.root)) {
                continue;
            }
            let Some(workspace) = self.workspace_mut(&root) else {
                continue;
            };
            workspace.index_is_old = true;
            let rules_changed = changed.iter().any(|path| path.ends_with(".gitignore"));
            if change.overflow || rules_changed || workspace.missing {
                self.read_again(&root, cx);
                continue;
            }
            let mut folders = BTreeSet::new();
            for path in changed {
                let Some(relative) = files::relative_to(&root, path) else {
                    continue;
                };
                // What is in the folder, and the folder itself: it may be the
                // one that is gone.
                for folder in [parent(&relative), &relative] {
                    if workspace.tree.is_read(folder) {
                        folders.insert(folder.to_owned());
                    }
                }
            }
            self.read_folders(&root, folders, cx);
        }
        self.look_at_listed_files(cx);
        // A folder that moved takes its files along without naming them.
        self.check_files(
            |file| {
                change.paths.iter().any(|path| file.starts_with(path))
                    || (change.overflow && file.starts_with(&change.root))
            },
            window,
            cx,
        );
    }

    /// Lists the files of all workspaces for Go to, where that has not been
    /// done or is out of date.
    pub fn index_files(&mut self, cx: &mut Context<Self>) {
        for workspace in &mut self.workspaces {
            if workspace.indexing || (workspace.index.is_some() && !workspace.index_is_old) {
                continue;
            }
            workspace.indexing = true;
            workspace.index_is_old = false;
            let root = workspace.root.clone();
            cx.spawn(async move |this, cx| {
                let walk = {
                    let root = root.clone();
                    async move { files::all(&root, MOST_FILES) }
                };
                let index = cx.background_spawn(walk).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(workspace) = this.workspace_mut(&root) {
                        workspace.indexing = false;
                        workspace.index = Some(Arc::new(index));
                        this.refresh_go_to(cx);
                    }
                });
            })
            .detach();
        }
    }

    // The keys of the tree

    /// Every line of the tree, from top to bottom.
    pub fn places(&self) -> Vec<Place> {
        let mut places = Vec::new();
        for workspace in &self.workspaces {
            let place = |relative: &str| Place {
                root: workspace.root.clone(),
                relative: relative.to_owned(),
            };
            places.push(place(""));
            let lines = workspace.tree.lines().into_iter();
            places.extend(lines.map(|line| place(&line.entry.relative)));
        }
        places
    }

    pub fn select_place(&mut self, place: Place, cx: &mut Context<Self>) {
        self.tree_cursor = Some(place);
        self.show_tree_cursor();
        cx.notify();
    }

    fn show_tree_cursor(&self) {
        let places = self.places();
        let cursor = self.tree_cursor.as_ref();
        if let Some(ix) = places.iter().position(|place| Some(place) == cursor) {
            self.tree_scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    pub fn move_in_tree(&mut self, down: bool, cx: &mut Context<Self>) {
        let mut places = self.places();
        let cursor = self.tree_cursor.as_ref();
        let at = places.iter().position(|place| Some(place) == cursor);
        let next = match (at, down) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(places.len().saturating_sub(1)),
            (Some(at), false) => at.saturating_sub(1),
        };
        if next < places.len() {
            self.select_place(places.swap_remove(next), cx);
        }
    }

    /// Whether a line is a folder, and whether it is open.
    pub fn folder_state(&self, place: &Place) -> Option<bool> {
        let workspace = self
            .workspaces
            .iter()
            .find(|workspace| workspace.root == place.root)?;
        let is_folder = place.is_workspace()
            || workspace
                .tree
                .lines()
                .iter()
                .any(|line| line.entry.relative == place.relative && line.entry.is_dir);
        is_folder.then(|| workspace.tree.expanded.contains(&place.relative))
    }

    /// Opens a file, or opens or closes a folder.
    pub fn activate_place(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.tree_cursor = Some(place.clone());
        match self.folder_state(place) {
            Some(open) => self.set_open(&place.root, &place.relative, !open, cx),
            None => self.open_file(&place.path(), window, cx),
        }
    }

    pub fn activate_selected_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.tree_cursor.clone() {
            self.activate_place(&place, window, cx);
        }
    }

    /// `→`: opens a folder, and goes into one that is open.
    pub fn open_selected_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.tree_cursor.clone() else {
            return;
        };
        match self.folder_state(&place) {
            Some(true) => self.move_in_tree(true, cx),
            _ => self.activate_place(&place, window, cx),
        }
    }

    /// `←`: closes a folder, and otherwise goes to the one around it.
    pub fn close_selected_place(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.tree_cursor.clone() else {
            return;
        };
        if self.folder_state(&place) == Some(true) {
            self.set_open(&place.root, &place.relative, false, cx);
        } else if !place.is_workspace() {
            let relative = parent(&place.relative).to_owned();
            self.select_place(
                Place {
                    root: place.root,
                    relative,
                },
                cx,
            );
        }
    }

    /// Opens the folders above a file and selects it.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(place) = self.place_of(path) else {
            return false;
        };
        if let Some(workspace) = self.workspace_mut(&place.root) {
            workspace.tree.open_to(&place.relative);
            let expanded = workspace.tree.expanded.iter();
            let unread: Vec<String> = expanded
                .filter(|folder| !workspace.tree.is_read(folder))
                .cloned()
                .collect();
            self.read_folders(&place.root, unread, cx);
        }
        self.select_place(place, cx);
        true
    }

    // File actions

    /// The folder for something new: the selected one, or the one around the
    /// selected file.
    fn folder_for_new(&self, place: &Place) -> Place {
        match self.folder_state(place) {
            Some(_) => place.clone(),
            None => Place {
                root: place.root.clone(),
                relative: parent(&place.relative).to_owned(),
            },
        }
    }

    /// Where the panel for moving a note opens.
    pub fn likely_folder(&self) -> PathBuf {
        match (&self.tree_cursor, self.workspaces.first()) {
            (Some(place), _) => self.folder_for_new(place).path(),
            (None, Some(workspace)) => workspace.root.clone(),
            (None, None) => std::env::home_dir().unwrap_or_default(),
        }
    }

    pub fn ask_for_new(
        &mut self,
        kind: FileKind,
        place: &Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = self.folder_for_new(place);
        let name = file_name(&folder.path());
        let title = match kind {
            FileKind::File => t!("name.new_file", folder = name),
            FileKind::Folder => t!("name.new_folder", folder = name),
        };
        self.ask_for_name(
            title.into_owned(),
            t!("name.create").into_owned(),
            "",
            window,
            cx,
            move |this, name, window, cx| {
                let made = match kind {
                    FileKind::File => files::create_file(&folder.path(), name)?,
                    FileKind::Folder => files::create_folder(&folder.path(), name)?,
                };
                this.set_open(&folder.root, &folder.relative, true, cx);
                if kind == FileKind::File {
                    this.open_file(&made, window, cx);
                }
                this.reveal(&made, cx);
                Ok(())
            },
        );
    }

    pub fn ask_to_rename(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        if place.is_workspace() {
            return;
        }
        let from = place.path();
        let name = file_name(&from);
        self.ask_for_name(
            t!("name.rename", name = name).into_owned(),
            t!("name.rename_confirm").into_owned(),
            &name,
            window,
            cx,
            move |this, name, _, cx| {
                let to = files::rename(&from, name)?;
                this.renamed(&from, &to, cx);
                Ok(())
            },
        );
    }

    /// Everything that knows the old path learns the new one.
    fn renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if let Some(path) = tab.item.file().and_then(|path| moved(path, from, to)) {
                tab.item = Item::File(path);
                set_language(tab, cx);
            }
        }
        for (_, tab) in &mut self.closed {
            if let Some(path) = tab.item.file().and_then(|path| moved(path, from, to)) {
                tab.item = Item::File(path);
            }
        }
        for file in &mut self.listed_files {
            if let Some(path) = moved(&file.kept.path, from, to) {
                file.kept.path = path;
            }
        }
        if let Some(Item::File(path)) = &mut self.list_selection
            && let Some(renamed) = moved(path, from, to)
        {
            *path = renamed;
        }
        self.unsaved = std::mem::take(&mut self.unsaved)
            .into_iter()
            .map(|path| moved(&path, from, to).unwrap_or(path))
            .collect();
        self.autosave.renamed(from.to_path_buf(), to.to_path_buf());
        if let (Some(old), Some(new)) = (self.place_of(from), self.place_of(to))
            && let Some(workspace) = self.workspace_mut(&old.root)
        {
            workspace.tree.renamed(&old.relative, &new.relative);
            self.read_folders(&old.root, [parent(&new.relative).to_owned()], cx);
        }
        self.reveal(to, cx);
        self.tab_changed(cx);
    }

    /// Asks, and then moves a file or folder to the Trash. A workspace is only
    /// taken off the list, which needs no question.
    pub fn ask_to_trash(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        if place.is_workspace() {
            self.remove_workspace(&place.root.clone(), window, cx);
            return;
        }
        let path = place.path();
        let unsaved = self.unsaved.iter().any(|file| file.starts_with(&path));
        let detail = match (self.folder_state(place).is_some(), unsaved) {
            (_, true) => t!("trash.unsaved"),
            (true, false) => t!("trash.folder"),
            (false, false) => t!("trash.file"),
        }
        .into_owned();
        let title = t!("trash.title", name = file_name(&path)).into_owned();
        // While the question is there, it has the focus.
        let lists = [&self.tree_focus, &self.list_focus];
        let list = lists.into_iter().find(|list| list.is_focused(window));
        let list = list.cloned();
        let this = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (this, path, list) = (this.clone(), path.clone(), list.clone());
            alert
                .w(px(380.))
                .title(title.clone())
                .description(detail.clone())
                .show_cancel(true)
                .cancel_text(t!("delete.cancel"))
                .ok_text(t!("trash.confirm"))
                .on_ok(move |_, window, cx| {
                    let _ =
                        this.update(cx, |this, cx| this.trash(&path, list.as_ref(), window, cx));
                    true
                })
        });
    }

    /// `list` is where the keys were, and are after it.
    fn trash(
        &mut self,
        path: &Path,
        list: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = move_to_trash(path) {
            notify_failure("trash.failed", &error, window, cx);
            return;
        }
        let edited: Vec<PathBuf> = self
            .unsaved
            .extract_if(|file| file.starts_with(path))
            .collect();
        for file in edited {
            self.save_failures.remove(&Item::File(file.clone()));
            self.autosave.forget_file(file);
        }
        let is_gone =
            |tab: &Tab| -> bool { tab.item.file().is_some_and(|file| file.starts_with(path)) };
        while let Some(ix) = self.tabs.iter().position(is_gone) {
            self.remove_tab(ix, window, cx);
        }
        if let Some(place) = self.place_of(path) {
            let folder = parent(&place.relative).to_owned();
            self.move_in_tree(false, cx);
            self.read_folders(&place.root, [folder], cx);
        }
        self.select_past(&Item::File(path.to_path_buf()));
        self.listed_files
            .retain(|file| !file.kept.path.starts_with(path));
        if let Some(list) = list {
            list.focus(window, cx);
        }
        self.session_changed();
        cx.notify();
    }

    pub fn copy_path(&self, path: &Path, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(
            path.to_string_lossy().into_owned(),
        ));
    }

    /// The file or folder the commands are about: the selected line of the
    /// tree or the Notes list while it has the focus, and otherwise the file
    /// in the tab.
    pub fn current_place(&self, window: &Window) -> Option<Place> {
        if self.tree_focus.is_focused(window) {
            return self.tree_cursor.clone();
        }
        let selected = self.list_selection.as_ref().and_then(Item::file);
        let selected = selected.filter(|_| self.list_focus.is_focused(window));
        self.place_or_folder_of(selected.or(self.active_tab().item.file())?)
    }

    /// Where a file is. One in no workspace counts as one in its own folder.
    pub fn place_or_folder_of(&self, path: &Path) -> Option<Place> {
        self.place_of(path).or_else(|| {
            Some(Place {
                root: path.parent()?.to_path_buf(),
                relative: file_name(path),
            })
        })
    }

    /// Asks for a name and does something with it. The question stays until
    /// that works.
    fn ask_for_name(
        &mut self,
        title: String,
        confirm: String,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &str, &mut Window, &mut Context<Self>) -> Result<(), Error> + 'static,
    ) {
        let question = cx.new(|cx| NameQuestion::new(name, window, cx));
        let input = question.read(cx).input.clone();
        let this = cx.weak_entity();
        let act = std::rc::Rc::new(act);
        window.open_alert_dialog(cx, {
            let question = question.clone();
            move |alert, _, _| {
                let (this, question, act) = (this.clone(), question.clone(), act.clone());
                alert
                    .w(px(380.))
                    .title(title.clone())
                    .child(question.clone())
                    .show_cancel(true)
                    .cancel_text(t!("delete.cancel"))
                    .ok_text(confirm.clone())
                    .on_ok(move |_, window, cx| {
                        let name = question.read(cx).input.read(cx).value();
                        let name = name.trim().to_owned();
                        let problem = if files::is_valid_name(&name) {
                            let done = this.update(cx, |this, cx| act(this, &name, window, cx));
                            match done {
                                Ok(Err(error)) if error.is_name_taken() => {
                                    Some(t!("name.taken").into_owned())
                                }
                                Ok(Err(error)) => Some(error.reason()),
                                _ => None,
                            }
                        } else {
                            Some(t!("name.invalid").into_owned())
                        };
                        let done = problem.is_none();
                        question.update(cx, |question, cx| {
                            question.problem = problem.map(Into::into);
                            cx.notify();
                        });
                        done
                    })
            }
        });
        // The dialog takes the focus when it opens; the field gets it after.
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
    }
}

/// The field for a name, and what is wrong with the name.
struct NameQuestion {
    input: Entity<InputState>,
    problem: Option<SharedString>,
    _subscription: Subscription,
}

impl NameQuestion {
    fn new(name: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).default_value(name.to_owned());
            // Typing replaces the name and leaves the extension.
            let stem = name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len());
            input.set_selected_range(0..stem, cx);
            input
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.problem = None;
                cx.notify();
            }
        });
        Self {
            input,
            problem: None,
            _subscription: subscription,
        }
    }
}

impl Render for NameQuestion {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(6.))
            .child(Input::new(&self.input).aria_label(t!("name.label")))
            .child(
                div()
                    .h(px(18.))
                    .text_size(px(12.))
                    .text_color(color(Role::Notice))
                    .children(self.problem.clone()),
            )
    }
}
