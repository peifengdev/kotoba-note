//! The window as a whole, without a screen: what the commands do to the tabs
//! and to the disk, with the panels of macOS answered by the test.

use std::path::{Path, PathBuf};

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext, WindowOptions, point, px};
use kotoba_note_core::config::{self, Config};
use kotoba_note_core::session::{self, Session};
use tempfile::TempDir;

use crate::view::AppView;
use crate::{commands, language, theme};

struct Desk {
    folder: TempDir,
    app: Entity<AppView>,
    cx: VisualTestContext,
}

impl Desk {
    async fn new(cx: &mut TestAppContext) -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("work")).unwrap();
        Self::open(folder, cx).await
    }

    /// Opens the app on a data folder, as at launch.
    async fn open(folder: TempDir, cx: &mut TestAppContext) -> Self {
        // The notes are written by a thread of the core.
        cx.executor().allow_parking();
        let data = folder.path().join("data");
        let opened = cx.update(|cx| {
            let config = Config::load(&config::path(&data));
            let session = Session::load(&session::path(&data));
            gpui_kit::init(cx);
            language::apply(&config);
            theme::apply(config.theme, cx);
            commands::bind_keys(cx);
            let (_, requests) = async_channel::unbounded();
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                gpui_kit::AppContext::new(cx, |cx| {
                    AppView::new(data, config, session, requests, window, cx)
                })
            })
        });
        let (window, app) = opened.await.unwrap();
        let cx = VisualTestContext::from_window(window, cx);
        let mut desk = Self { folder, app, cx };
        desk.settle();
        desk
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
    }

    /// The folder for files, in the spelling the app uses.
    fn work(&self) -> PathBuf {
        std::fs::canonicalize(self.folder.path().join("work")).unwrap()
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.work().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn open_paths(&mut self, paths: &[&Path]) {
        let paths: Vec<PathBuf> = paths.iter().map(|path| path.to_path_buf()).collect();
        self.app.clone().update_in(&mut self.cx, |app, window, cx| {
            app.open_paths(&paths, window, cx)
        });
        self.settle();
    }

    fn flush(&mut self) {
        let failed = self.app.read_with(&self.cx, |app, _| app.autosave.flush());
        assert!(failed.is_empty());
        self.settle();
    }

    fn text(&self) -> String {
        self.app.read_with(&self.cx, |app, cx| {
            app.active_tab().text(cx).unwrap().to_string()
        })
    }

    fn titles(&self) -> Vec<String> {
        self.app.read_with(&self.cx, |app, _| {
            let tabs = app.tabs.iter();
            tabs.map(|tab| tab.display_title().to_string()).collect()
        })
    }

    fn unsaved(&self) -> Vec<PathBuf> {
        self.app
            .read_with(&self.cx, |app, _| app.unsaved.iter().cloned().collect())
    }

    fn notes_on_disk(&self) -> usize {
        std::fs::read_dir(self.folder.path().join("data/notes")).map_or(0, |notes| {
            let names = notes.map(|note| note.unwrap().file_name());
            names
                .filter(|name| name.to_string_lossy().ends_with(".md"))
                .count()
        })
    }
}

#[gpui_kit::test]
async fn a_note_moves_into_a_folder_and_goes_on_as_a_file(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("My/plan");
    desk.flush();
    assert_eq!(desk.notes_on_disk(), 1);

    desk.keys("cmd-s");
    let target = desk.work().join("plan.md");
    desk.cx
        .simulate_new_path_selection(|_| Some(target.clone()));
    desk.settle();
    desk.flush();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "My/plan");
    assert_eq!(desk.titles(), ["plan.md"]);
    assert_eq!(desk.notes_on_disk(), 0);

    // It is a file now: edits wait for ⌘S.
    desk.type_text("!");
    desk.flush();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "My/plan");
    assert_eq!(desk.unsaved(), std::slice::from_ref(&target));
    desk.keys("cmd-s");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "My/plan!");
    assert!(desk.unsaved().is_empty());
}

#[gpui_kit::test]
async fn a_note_stays_when_the_panel_is_cancelled_or_the_write_fails(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("keep me");
    desk.keys("cmd-s");
    desk.cx.simulate_new_path_selection(|_| None);
    desk.settle();
    desk.keys("cmd-s");
    desk.cx
        .simulate_new_path_selection(|_| Some("/no/such/folder/note.md".into()));
    desk.settle();
    desk.flush();
    assert_eq!(desk.titles(), ["keep me"]);
    assert_eq!(desk.notes_on_disk(), 1);
}

#[gpui_kit::test]
async fn a_click_beside_the_controls_keeps_the_focus(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let size = desk.cx.update(|window, _| window.viewport_size());
    // The empty part of the tab strip, and the middle of the status bar.
    let beside = [
        point(size.width - px(40.), px(20.)),
        point(size.width * 0.5, size.height - px(8.)),
    ];
    for place in beside {
        desk.cx.simulate_click(place, Modifiers::default());
        desk.type_text("on");
    }
    assert_eq!(desk.text(), "onon");
}

#[gpui_kit::test]
async fn a_note_moved_onto_itself_is_not_deleted(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("keep me");
    desk.flush();
    let notes = std::fs::read_dir(desk.folder.path().join("data/notes")).unwrap();
    let own = notes.map(|note| note.unwrap().path()).next().unwrap();
    desk.keys("cmd-s");
    desk.cx.simulate_new_path_selection(|_| Some(own.clone()));
    desk.settle();
    desk.flush();
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "keep me");
    assert_eq!(desk.titles(), ["keep me"]);
}

#[gpui_kit::test]
async fn a_note_that_replaces_an_open_file_joins_its_tab(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let target = desk.write("plan.md", "old");
    desk.open_paths(&[&target]);
    desk.keys("cmd-n");
    desk.type_text("new");
    desk.keys("cmd-s");
    desk.cx
        .simulate_new_path_selection(|_| Some(target.clone()));
    desk.settle();
    desk.flush();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
    assert_eq!(desk.titles(), ["Untitled", "plan.md"]);
    assert_eq!(desk.text(), "new");
}

#[gpui_kit::test]
async fn the_open_panel_adds_folders_and_opens_files(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("a.md", "text");
    let folder = desk.work();
    desk.keys("cmd-o");
    let chosen = vec![folder.clone(), file];
    desk.cx.simulate_path_prompt_response(|_| Some(chosen));
    desk.settle();
    assert_eq!(desk.text(), "text");
    let saved = Config::load(&config::path(&desk.folder.path().join("data")));
    assert_eq!(saved.workspaces, std::slice::from_ref(&folder));

    // Taking it off the list leaves the folder alone.
    desk.app.clone().update_in(&mut desk.cx, |app, window, cx| {
        app.remove_workspace(&folder, window, cx)
    });
    let saved = Config::load(&config::path(&desk.folder.path().join("data")));
    assert!(saved.workspaces.is_empty());
    assert!(folder.join("a.md").exists());
}

#[gpui_kit::test]
async fn unsaved_edits_are_there_after_closing_the_tab_and_after_a_restart(
    cx: &mut TestAppContext,
) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("a.md", "text");
    desk.open_paths(&[&file]);
    desk.type_text("more ");
    desk.keys("cmd-w");
    assert_eq!(desk.titles(), ["Untitled"]);
    desk.open_paths(&[&file]);
    assert_eq!(desk.text(), "more text");

    desk.flush();
    let Desk { folder, .. } = desk;
    let mut desk = Desk::open(folder, cx).await;
    assert_eq!(desk.text(), "more text");
    assert_eq!(desk.unsaved(), std::slice::from_ref(&file));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "text");

    // Undoing by hand is as good as saving.
    desk.keys("cmd-up shift-right shift-right shift-right shift-right shift-right backspace");
    assert_eq!(desk.text(), "text");
    assert!(desk.unsaved().is_empty());
}

#[gpui_kit::test]
async fn the_same_file_is_opened_once_however_it_is_spelled(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("a.md", "text");
    let link = desk.work().join("link.md");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    desk.open_paths(&[&file, &link]);
    assert_eq!(desk.titles(), ["Untitled", "a.md"]);
}
