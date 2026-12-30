//! The window as a whole, without a screen: what the commands do to the tabs
//! and to the disk, with the panels of macOS answered by the test.

use std::path::{Path, PathBuf};

use gpui_kit::{
    ClipboardItem, Entity, ExternalPaths, FileDropEvent, KeyUpEvent, Keystroke, Modifiers,
    ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, WindowOptions, point, px,
};
use kotoba_note_core::config::{self, Config};
use kotoba_note_core::markdown::Outline;
use kotoba_note_core::session::{self, Session, ViewMode};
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
            language::apply(config.language.as_deref());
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

    /// Presses the button that has the focus.
    fn press(&mut self) {
        self.keys("enter");
        let keystroke = Keystroke::parse("enter").unwrap();
        self.cx.simulate_event(KeyUpEvent { keystroke });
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

    /// The titles in the Notes list.
    fn listed(&self) -> Vec<String> {
        self.app.read_with(&self.cx, |app, _| {
            let now = jiff::ZonedDateTime::now();
            let entries = app.shown_entries().into_iter();
            let titles = entries.map(|entry| app.describe(entry, &now).0.to_string());
            titles.collect()
        })
    }

    /// Saves the note in front as a file.
    fn move_note(&mut self, target: &Path) {
        let target = target.to_path_buf();
        self.keys("cmd-s");
        self.cx.simulate_new_path_selection(|_| Some(target));
        self.settle();
        self.flush();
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
async fn a_note_saved_as_a_file_stays_in_the_list(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let target = desk.work().join("plan.md");
    desk.type_text("My plan");
    desk.move_note(&target);
    assert_eq!(desk.notes_on_disk(), 0);
    assert_eq!(desk.listed(), ["plan.md"]);

    // It opens from the list again.
    desk.keys("cmd-w");
    assert_eq!(desk.titles(), ["Untitled"]);
    desk.keys("cmd-shift-e enter");
    assert_eq!(desk.text(), "My plan");

    // A file that cannot be reached is not shown until it is back.
    let away = desk.work().join("away");
    std::fs::rename(&target, &away).unwrap();
    let look = |desk: &mut Desk| {
        let app = desk.app.clone();
        app.update(&mut desk.cx, |app, cx| app.look_at_listed_files(cx));
        desk.settle();
    };
    look(&mut desk);
    assert!(desk.listed().is_empty());
    std::fs::rename(&away, &target).unwrap();
    look(&mut desk);
    assert_eq!(desk.listed(), ["plan.md"]);

    // And it is there after the next launch.
    desk.keys("cmd-n");
    desk.type_text("another");
    desk.flush();
    let Desk { folder, .. } = desk;
    let desk = Desk::open(folder, cx).await;
    let mut listed = desk.listed();
    listed.sort();
    assert_eq!(listed, ["another", "plan.md"]);
}

#[gpui_kit::test]
async fn a_file_is_put_in_the_notes_list_and_taken_out(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("a.md", "text");
    desk.open_paths(&[&file]);
    desk.keys("alt-cmd-n");
    assert!(desk.listed().is_empty());
    desk.keys("alt-cmd-n");
    assert_eq!(desk.listed(), ["a.md"]);

    // From the list the key is about the selected line.
    desk.keys("cmd-n cmd-shift-e alt-cmd-n");
    assert!(desk.listed().is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "text");

    // A note is always in it.
    desk.keys("cmd-n");
    desk.type_text("note");
    desk.flush();
    desk.keys("alt-cmd-n");
    assert_eq!(desk.listed(), ["note"]);
}

#[gpui_kit::test]
async fn a_file_opened_by_itself_joins_the_notes_list(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    for ix in 1..=6 {
        desk.keys("cmd-n");
        desk.type_text(&format!("note {ix}"));
        desk.flush();
    }
    // One from long ago is not below the fold.
    let old = desk.write("old.md", "text");
    let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30);
    let handle = std::fs::File::options().write(true).open(&old).unwrap();
    handle.set_modified(long_ago).unwrap();
    let folder = desk.work();
    desk.open_paths(&[&folder, &old]);
    assert_eq!(desk.listed()[0], "old.md");

    // What cannot be shown does not, nor does a file chosen in the app.
    let picture = desk.work().join("picture.dat");
    std::fs::write(&picture, b"\x00\xff\x00").unwrap();
    desk.open_paths(&[&picture]);
    let chosen = desk.write("chosen.md", "text");
    let app = desk.app.clone();
    app.update_in(&mut desk.cx, |app, window, cx| {
        app.open_file(&chosen, window, cx)
    });
    desk.settle();
    assert_eq!(desk.listed()[..2], ["old.md", "note 6"]);

    // It is still first after the next launch.
    desk.flush();
    let Desk { folder, .. } = desk;
    let desk = Desk::open(folder, cx).await;
    assert_eq!(desk.listed()[0], "old.md");
}

#[gpui_kit::test]
async fn a_file_dropped_on_the_window_joins_the_notes_list(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("dropped.md", "text");
    let position = desk.cx.update(|window, _| window.viewport_size());
    let position = point(position.width * 0.6, position.height * 0.5);
    let paths = ExternalPaths(vec![file].into());
    let events = [
        FileDropEvent::Entered { position, paths },
        FileDropEvent::Pending { position },
        FileDropEvent::Submit { position },
    ];
    for event in events {
        desk.cx.simulate_event(event);
        desk.settle();
    }
    assert_eq!(desk.text(), "text");
    assert_eq!(desk.listed(), ["dropped.md"]);
}

#[gpui_kit::test]
async fn a_note_opened_from_its_folder_is_that_note(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("note");
    desk.flush();
    desk.keys("cmd-w");
    let notes = std::fs::read_dir(desk.folder.path().join("data/notes")).unwrap();
    let own = notes.map(|note| note.unwrap().path()).next().unwrap();
    desk.open_paths(&[&own]);
    assert!(desk.titles().contains(&"note".to_owned()));
    assert_eq!(desk.listed(), ["note"]);
}

#[gpui_kit::test]
async fn a_listed_file_keeps_its_place_when_it_is_renamed(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let folder = desk.work();
    desk.open_paths(&[&folder]);
    desk.type_text("plan");
    desk.move_note(&folder.join("plan.md"));
    let app = desk.app.clone();
    app.update_in(&mut desk.cx, |app, window, cx| {
        let place = app.current_place(window).unwrap();
        app.ask_to_rename(&place, window, cx)
    });
    desk.settle();
    desk.type_text("trip");
    desk.keys("enter");
    assert!(folder.join("trip.md").exists());
    assert_eq!(desk.listed(), ["trip.md"]);
    assert_eq!(desk.titles(), ["trip.md"]);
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
        point(size.width * 0.6, px(20.)),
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

const TASKS: &str = "# Plan\n\n- [ ] one\n- [x] two\n  - [ ] three\n\ntext\n";

impl Desk {
    fn mode(&self) -> ViewMode {
        self.app
            .read_with(&self.cx, |app, _| app.active_tab().mode())
    }

    /// Waits as long as the preview does.
    fn wait(&mut self) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(500));
        self.settle();
    }

    /// The text the preview was made from, if there is one.
    fn shown(&mut self) -> Option<String> {
        self.wait();
        self.app.read_with(&self.cx, |app, cx| {
            let preview = app.active_tab().preview.as_ref()?;
            Some(preview.view.read(cx).rendered_text().source().to_string())
        })
    }

    /// Clicks the box of a task, counted from 0, in the preview.
    fn click_task(&mut self, count: usize) {
        self.wait();
        let source = self.text();
        let mark = source.match_indices("- [").nth(count).unwrap().0 + 2;
        self.app.clone().update_in(&mut self.cx, |app, window, cx| {
            app.toggle_shown_task(mark..mark + 3, window, cx)
        });
        self.settle();
    }
}

#[gpui_kit::test]
async fn a_task_changes_one_character_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("plan.md", TASKS);
    desk.open_paths(&[&file]);
    desk.keys("cmd-e");
    assert_eq!(desk.mode(), ViewMode::Preview);
    assert_eq!(desk.shown().as_deref(), Some(TASKS));

    desk.click_task(2);
    let changed = TASKS.replace("[ ] three", "[x] three");
    assert_eq!(desk.text(), changed);
    assert_eq!(desk.shown().as_deref(), Some(changed.as_str()));
    desk.click_task(1);
    assert_eq!(desk.text(), changed.replace("[x] two", "[ ] two"));

    // Each is a step of its own, also from the text.
    desk.keys("cmd-e cmd-z");
    assert_eq!(desk.text(), changed);
    desk.keys("cmd-z");
    assert_eq!(desk.text(), TASKS);
    assert!(desk.unsaved().is_empty());
}

#[gpui_kit::test]
async fn the_task_command_is_about_the_line_of_the_cursor(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("plan.md", TASKS);
    desk.open_paths(&[&file]);
    // The heading has no task.
    desk.keys("cmd-l");
    assert_eq!(desk.text(), TASKS);
    desk.keys("down down cmd-l");
    let changed = TASKS.replace("[ ] one", "[x] one");
    assert_eq!(desk.text(), changed);
    // The cursor stayed where it was.
    desk.type_text("!");
    assert_eq!(desk.text(), changed.replace("- [x] one", "!- [x] one"));
    desk.keys("cmd-z cmd-z");
    assert_eq!(desk.text(), TASKS);
}

#[gpui_kit::test]
async fn only_markdown_has_a_preview(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let code = desk.write("main.rs", "fn main() {}\n");
    desk.open_paths(&[&code]);
    desk.keys("cmd-e cmd-\\");
    assert_eq!(desk.mode(), ViewMode::Edit);
    assert_eq!(desk.shown(), None);
    for name in ["a.md", "b.markdown", "c.mdx"] {
        let file = desk.write(name, "text");
        desk.open_paths(&[&file]);
        desk.keys("cmd-\\");
        assert_eq!(desk.mode(), ViewMode::Split, "{name}");
        assert_eq!(desk.shown().as_deref(), Some("text"));
    }
}

#[gpui_kit::test]
async fn a_text_without_a_preview_is_edited_or_only_read(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let code = desk.write("main.rs", "fn main() {}\r\n");
    desk.open_paths(&[&code]);
    desk.type_text("// a\n");
    desk.cx.simulate_accessibility_activation();
    let seen = spoken(&mut desk).join("\n");
    for line in [
        "Tab \"Edit\" selected=true",
        "Tab \"View\"",
        "Label \"20 B\"",
    ] {
        assert!(seen.contains(line), "{line} in {seen}");
    }
    assert!(!seen.contains("Read only"));

    // Nothing that is typed, pasted or cut changes the text.
    desk.keys("cmd-e");
    let seen = spoken(&mut desk).join("\n");
    for line in ["Tab \"View\" selected=true", "Label \"Read only\""] {
        assert!(seen.contains(line), "{line} in {seen}");
    }
    desk.type_text("typed");
    desk.keys("backspace enter cmd-a cmd-x cmd-v");
    assert_eq!(desk.text(), "// a\nfn main() {}\n");

    // It is saved as it is, and still only read the next time.
    desk.keys("cmd-s");
    assert_eq!(
        std::fs::read_to_string(&code).unwrap(),
        "// a\r\nfn main() {}\r\n"
    );
    desk.flush();
    let folder = desk.folder;
    let mut desk = Desk::open(folder, cx).await;
    desk.type_text("typed");
    assert_eq!(desk.text(), "// a\nfn main() {}\n");

    desk.keys("cmd-e");
    desk.type_text("typed");
    assert!(desk.text().contains("typed"));
}

#[gpui_kit::test]
async fn the_view_of_every_tab_is_kept(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let (a, b) = (desk.write("a.md", "one"), desk.write("b.md", "two"));
    desk.open_paths(&[&a]);
    desk.keys("cmd-e");
    desk.open_paths(&[&b]);
    assert_eq!(desk.mode(), ViewMode::Edit);
    desk.keys("cmd-\\");
    desk.open_paths(&[&a]);
    assert_eq!(desk.mode(), ViewMode::Preview);

    desk.flush();
    let saved = Session::load(&session::path(&desk.folder.path().join("data")));
    let modes: Vec<ViewMode> = saved.tabs.iter().map(|tab| tab.mode).collect();
    assert!(modes.ends_with(&[ViewMode::Preview, ViewMode::Split]));
}

#[gpui_kit::test]
async fn the_preview_waits_while_keys_are_typed(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.keys("cmd-\\");
    desk.type_text("a");
    desk.type_text("b");
    assert_eq!(desk.text(), "ab");
    let source = |desk: &Desk| {
        desk.app.read_with(&desk.cx, |app, cx| {
            let preview = app.active_tab().preview.as_ref().unwrap();
            preview.view.read(cx).rendered_text().source().to_string()
        })
    };
    assert_eq!(source(&desk), "");
    assert_eq!(desk.shown().as_deref(), Some("ab"));
}

#[gpui_kit::test]
async fn a_text_that_is_too_long_can_still_be_edited(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let long = "a line of text\n\n".repeat(70_000);
    let file = desk.write("long.md", &long);
    desk.open_paths(&[&file]);
    desk.keys("cmd-\\");
    assert_eq!(desk.shown().as_deref(), Some(""));
    desk.type_text("!");
    assert_eq!(desk.text().len(), long.len() + 1);
}

#[gpui_kit::test]
async fn links_open_files_and_nothing_else(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("secret.md", "outside");
    std::fs::create_dir(desk.work().join("web")).unwrap();
    let file = desk.write("web/a.md", "text");
    desk.write("web/b c.md", "# Top\n\n## Next steps\n");
    let folder = desk.work().join("web");
    desk.open_paths(&[&folder, &file]);
    desk.keys("cmd-e");
    let follow = |desk: &mut Desk, address: &str| {
        desk.app.clone().update_in(&mut desk.cx, |app, window, cx| {
            app.follow_link(address, window, cx)
        });
        desk.wait();
    };
    let tabs = desk.titles().len();
    for address in [
        "gone.md",
        "../secret.md",
        "/etc/hosts",
        "file:///etc/hosts",
        "javascript:alert(1)",
        "#nowhere",
        ".",
    ] {
        follow(&mut desk, address);
        assert_eq!(desk.titles().len(), tabs, "{address}");
        assert_eq!(desk.text(), "text");
    }
    follow(&mut desk, "b%20c.md#next-steps");
    assert_eq!(desk.titles().last().unwrap(), "b c.md");
    assert_eq!(desk.mode(), ViewMode::Preview);
}

/// The scroll position and the links to headings count on this.
#[gpui_kit::test]
async fn the_preview_has_the_blocks_of_the_outline(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let text = "---\ntitle: x\n---\n\n# One\n\ntext\ntext\n\n- a\n- b\n\n  c\n\n> quote\n\n\
        ```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n<div>\n\nhtml\n\n</div>\n\n\
        ---\n\n![x](x.png)\n\n[ref]: https://example.com\n\n1. one\n\n$$\nx\n$$\n\nend\n";
    let file = desk.write("all.md", text);
    desk.open_paths(&[&file]);
    desk.keys("cmd-e");
    assert_eq!(desk.shown().as_deref(), Some(text));
    let blocks = desk.app.read_with(&desk.cx, |app, cx| {
        let preview = app.active_tab().preview.as_ref().unwrap();
        preview.view.read(cx).list_state().item_count()
    });
    assert_eq!(blocks, Outline::of(text).len());
}

#[gpui_kit::test]
async fn preview_text_can_be_copied(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("a.md", "# Title\n\nSome **bold** text.\n");
    desk.open_paths(&[&file]);
    desk.keys("cmd-e");
    desk.wait();
    desk.keys("cmd-a cmd-c");
    let copied = desk.cx.read_from_clipboard().and_then(|item| item.text());
    let copied = copied.unwrap();
    assert!(copied.contains("Title") && copied.contains("Some bold text."));
}

#[gpui_kit::test]
async fn each_side_of_split_follows_the_other(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let text: String = (0..200)
        .map(|ix| format!("## Part {ix}\n\ntext\n\n"))
        .collect();
    let file = desk.write("long.md", &text);
    desk.open_paths(&[&file]);
    desk.keys("cmd-\\");
    desk.wait();
    // The first line in view on each side.
    let places = |desk: &mut Desk| {
        for _ in 0..4 {
            desk.cx.update(|window, _| window.refresh());
            desk.settle();
        }
        desk.app.read_with(&desk.cx, |app, cx| {
            let tab = app.active_tab();
            let editor = tab.editor().unwrap().read(cx);
            let list = tab.preview.as_ref().unwrap().view.read(cx);
            let block = list.list_state().logical_scroll_top().item_ix;
            (
                -editor.scroll_y_f64() / f64::from(theme::line_height()),
                block as f64 * 2.,
            )
        })
    };
    let size = desk.cx.update(|window, _| window.viewport_size());
    let scroll = |desk: &mut Desk, x: f32, y: f32| {
        desk.cx.simulate_event(ScrollEvent {
            position: point(size.width * x, size.height * 0.5),
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            ..Default::default()
        });
    };
    assert_eq!(places(&mut desk), (0., 0.));
    for (x, y) in [(0.9, -3000.), (0.4, -2000.), (0.9, 1500.)] {
        let before = places(&mut desk);
        scroll(&mut desk, x, y);
        let after = places(&mut desk);
        assert!((after.0 - before.0).abs() > 20., "{before:?} {after:?}");
        assert!((after.0 - after.1).abs() < 12., "{after:?}");
        // Nothing moves on its own after that.
        assert_eq!(places(&mut desk), after);
    }
    // Both ends meet.
    scroll(&mut desk, 0.9, -1e6);
    let end = places(&mut desk);
    assert!(end.0 > 700. && end.1 > 700., "{end:?}");
}

#[gpui_kit::test]
async fn a_found_line_opens_where_it_is_now(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let lines: String = (0..200).map(|line| format!("line {line}\n")).collect();
    let plan = desk.write("plan.md", &lines.replace("line 150\n", "the Needle here\n"));
    desk.write("other.txt", "needle\n");
    desk.open_paths(&[&desk.work(), &plan]);
    // An edit above it that is not saved, and the preview in front.
    desk.type_text("new\n");
    desk.keys("cmd-e");
    assert_eq!(desk.mode(), ViewMode::Preview);

    desk.keys("cmd-shift-f");
    desk.type_text("needle");
    desk.wait();
    desk.keys("down enter");
    assert_eq!(desk.titles().last().unwrap(), "plan.md");
    assert_eq!(desk.mode(), ViewMode::Edit);
    let (text, selection) = desk.app.read_with(&desk.cx, |app, cx| {
        let editor = app.active_tab().editor().unwrap().read(cx);
        (editor.text().to_string(), editor.selections())
    });
    let start = text.find("Needle").unwrap();
    assert_eq!(selection, [(start..start + 6, false)]);

    // It opens again with the same query.
    desk.keys("cmd-shift-f");
    let query = desk.app.read_with(&desk.cx, |app, cx| {
        app.search.as_ref().unwrap().read(cx).query(cx)
    });
    assert_eq!(query, "needle");
}

#[gpui_kit::test]
async fn the_notes_folder_changes_with_the_notes_or_without(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("first");
    desk.keys("cmd-n");
    desk.type_text("second");
    let folder = desk.work().join("notes");
    std::fs::create_dir(&folder).unwrap();
    let choose = |desk: &mut Desk, folder: &Path| {
        desk.flush();
        desk.keys("cmd-,");
        desk.press();
        // The theme and the language may come before the button.
        for _ in 0..2 {
            if !desk.cx.did_prompt_for_paths() {
                desk.keys("tab");
                desk.press();
            }
        }
        let folder = folder.to_path_buf();
        desk.cx
            .simulate_path_prompt_response(|_| Some(vec![folder.clone()]));
        desk.settle();
    };
    let count = |folder: &Path| std::fs::read_dir(folder).unwrap().count();
    let config = config::path(&desk.folder.path().join("data"));

    choose(&mut desk, &folder);
    assert_eq!(count(&folder), 0);
    desk.press();
    desk.flush();
    assert_eq!((count(&folder), desk.notes_on_disk()), (2, 0));
    assert_eq!(
        Config::load(&config).notes_folder.as_deref(),
        Some(folder.as_path())
    );
    assert_eq!(desk.titles(), ["first", "second"]);
    desk.keys("escape");
    desk.type_text("!");
    desk.flush();
    assert_eq!(count(&folder), 2);

    // Without them their tabs close, and the files stay.
    let other = desk.work().join("other");
    std::fs::create_dir(&other).unwrap();
    choose(&mut desk, &other);
    desk.keys("shift-tab");
    desk.press();
    desk.flush();
    assert_eq!((count(&folder), count(&other)), (2, 0));
    assert_eq!(desk.titles(), ["Untitled"]);
}

#[gpui_kit::test]
async fn more_and_more_places_are_selected(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("a cat and a cat");
    desk.keys("cmd-d cmd-d cmd-d");
    desk.type_text("dog");
    assert_eq!(desk.text(), "a dog and a dog");
}

impl Desk {
    fn selections(&self) -> Vec<std::ops::Range<usize>> {
        self.app.read_with(&self.cx, |app, cx| {
            let editor = app.active_tab().editor().unwrap().read(cx);
            let selections = editor.selections().into_iter();
            selections.map(|(place, _)| place).collect()
        })
    }

    /// The texts that are marked in the tab in front.
    fn marked(&self) -> Vec<String> {
        let text = self.text();
        self.app.read_with(&self.cx, |app, cx| {
            let marks = app.active_tab().marks().unwrap().get_ranges(cx);
            let texts = marks.into_iter().map(|place| text[place].to_owned());
            texts.collect()
        })
    }

    fn copied(&self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn put_on_clipboard(&self, text: &str) {
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(text.into()));
    }
}

fn only(place: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    vec![place]
}

#[gpui_kit::test]
async fn find_goes_from_place_to_place(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let file = desk.write("a.md", "Cat dog\ncat dog\nconcat\n");
    desk.open_paths(&[&file]);
    desk.keys("cmd-f");
    desk.type_text("cat");
    assert_eq!(desk.marked(), ["Cat", "cat", "cat"]);
    assert_eq!(desk.selections(), only(3..3));
    desk.keys("enter");
    assert_eq!(desk.selections(), only(11..11));
    desk.keys("enter enter");
    assert_eq!(desk.selections(), only(3..3));
    desk.keys("shift-enter");
    assert_eq!(desk.selections(), only(22..22));

    desk.keys("alt-cmd-w");
    assert_eq!(desk.marked(), ["Cat", "cat"]);
    desk.keys("alt-cmd-c");
    assert_eq!(desk.marked(), ["cat"]);
    // The text is as it was, and what was found is selected.
    desk.keys("escape");
    assert_eq!(desk.selections(), only(8..11));
    assert!(desk.marked().is_empty());
    assert_eq!(desk.text(), "Cat dog\ncat dog\nconcat\n");

    // The selected text is looked for, also with Control.
    desk.keys("right right shift-right shift-right shift-right ctrl-f");
    desk.keys("enter");
    assert_eq!(desk.marked(), ["dog", "dog"]);
    assert_eq!(desk.selections(), only(7..7));
    // From the text it goes on with ⌘G.
    let (app, cx) = (desk.app.clone(), &mut desk.cx);
    app.update_in(cx, |app, window, cx| app.focus_text(window, cx));
    desk.keys("cmd-g");
    assert_eq!(desk.selections(), only(15..15));
}

#[gpui_kit::test]
async fn find_follows_the_text_and_the_tab(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let (a, b) = (desk.write("a.txt", "x y\n"), desk.write("b.txt", "xx\n"));
    desk.open_paths(&[&a]);
    desk.keys("cmd-f");
    desk.type_text("x");
    assert_eq!(desk.marked(), ["x"]);
    let (app, cx) = (desk.app.clone(), &mut desk.cx);
    app.update_in(cx, |app, window, cx| app.focus_text(window, cx));
    desk.type_text("x");
    assert_eq!(desk.marked(), ["x", "x"]);

    desk.open_paths(&[&b]);
    assert_eq!(desk.marked(), ["x", "x"]);
    desk.keys("ctrl-shift-tab");
    assert_eq!(desk.marked(), ["x", "x"]);
    desk.keys("cmd-f escape");
    desk.keys("ctrl-tab");
    assert!(desk.marked().is_empty());
}

/// Only what is near is marked, so that typing stays quick in a text full of
/// places.
#[gpui_kit::test]
async fn marks_follow_the_scrolling(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let text = (0..3000).map(|line| format!("cat {line:04}\n"));
    let file = desk.write("a.txt", &text.collect::<String>());
    desk.open_paths(&[&file]);
    desk.keys("cmd-f");
    desk.type_text("cat");
    let marked_lines = |desk: &Desk| {
        desk.app.read_with(&desk.cx, |app, cx| {
            let marks = app.active_tab().marks().unwrap().get_ranges(cx);
            let lines = marks
                .into_iter()
                .map(|place| place.start / "cat 0000\n".len());
            lines.collect::<Vec<_>>()
        })
    };
    let lines = marked_lines(&desk);
    assert!(lines.contains(&0) && lines.len() < 1000, "{}", lines.len());

    // The last place comes before the first.
    desk.keys("shift-enter");
    let lines = marked_lines(&desk);
    assert!(lines.contains(&2999) && lines.len() < 1000);

    let editor = desk
        .app
        .read_with(&desk.cx, |app, _| app.active_tab().editor().cloned())
        .unwrap();
    let inside = editor.read_with(&desk.cx, |editor, _| editor.input_bounds().center());
    desk.cx.simulate_event(ScrollEvent {
        position: inside,
        delta: ScrollDelta::Lines(point(0., 1500.)),
        ..Default::default()
    });
    desk.settle();
    let lines = marked_lines(&desk);
    assert!(lines.contains(&1500) && lines.contains(&2999));
    assert!(!lines.contains(&0) && lines.len() < 1000);

    // Without the wheel, as when it follows the preview.
    editor.update(&mut desk.cx, |editor, cx| {
        editor.set_scroll_y_f64(-700. * f64::from(theme::line_height()), cx)
    });
    desk.settle();
    let lines = marked_lines(&desk);
    assert!(lines.contains(&700) && !lines.contains(&1500));

    // Every place is replaced, marked or not.
    desk.keys("tab");
    desk.type_text("dog");
    desk.keys("alt-cmd-enter");
    assert_eq!(desk.text().matches("dog").count(), 3000);
}

#[gpui_kit::test]
async fn what_is_found_is_replaced(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let text = "cat a\ncat b\ncat c\n";
    let file = desk.write("a.txt", text);
    desk.open_paths(&[&file]);
    desk.keys("cmd-f");
    desk.type_text("cat");
    desk.keys("tab");
    // What is put in is not found again.
    desk.type_text("cats");
    desk.keys("enter");
    assert_eq!(desk.text(), "cats a\ncat b\ncat c\n");
    desk.keys("enter");
    assert_eq!(desk.text(), "cats a\ncats b\ncat c\n");
    desk.keys("escape cmd-z cmd-z");
    assert_eq!(desk.text(), text);

    // All at once is one step back.
    desk.keys("alt-cmd-f");
    desk.type_text("猫");
    desk.keys("alt-cmd-enter");
    assert_eq!(desk.text(), "猫 a\n猫 b\n猫 c\n");
    assert!(desk.marked().is_empty());
    desk.keys("escape cmd-z");
    assert_eq!(desk.text(), text);

    // The place is shown before it is replaced.
    desk.keys("cmd-down cmd-f tab enter");
    assert_eq!(desk.text(), text);
    desk.keys("enter");
    assert_eq!(desk.text(), "猫 a\ncat b\ncat c\n");
}

#[gpui_kit::test]
async fn a_text_that_is_only_read_is_searched_and_not_replaced(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let text = "fn a() {}\nfn b() {}\n";
    let file = desk.write("main.rs", text);
    desk.open_paths(&[&file]);
    desk.keys("cmd-e alt-cmd-f");
    assert!(desk.marked().is_empty());
    desk.keys("cmd-f");
    desk.type_text("fn");
    assert_eq!(desk.marked(), ["fn", "fn"]);
    desk.keys("tab");
    desk.type_text("x");
    desk.keys("alt-cmd-enter enter");
    assert_eq!(desk.text(), text);
    desk.keys("escape");

    // A line is copied, and nothing cut or lost.
    desk.keys("cmd-up cmd-c");
    assert_eq!(desk.copied().as_deref(), Some("fn a() {}\n"));
    desk.put_on_clipboard("kept");
    desk.keys("cmd-x");
    assert_eq!(desk.copied().as_deref(), Some("kept"));
    assert_eq!(desk.text(), text);
}

#[gpui_kit::test]
async fn without_a_selection_whole_lines_are_copied_and_cut(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("one\ntwo\nthree");
    desk.keys("cmd-up right cmd-c");
    assert_eq!(desk.copied().as_deref(), Some("one\n"));
    assert_eq!(desk.selections(), only(1..1));
    // Above the line of the cursor, which stays in its place.
    desk.keys("down cmd-v");
    desk.type_text("|");
    assert_eq!(desk.text(), "one\none\nt|wo\nthree");
    desk.keys("cmd-z cmd-z");
    assert_eq!(desk.text(), "one\ntwo\nthree");

    desk.keys("cmd-up down ctrl-x");
    assert_eq!(desk.text(), "one\nthree");
    assert_eq!(desk.copied().as_deref(), Some("two\n"));
    desk.keys("cmd-up right ctrl-v");
    assert_eq!(desk.text(), "two\none\nthree");

    // Text from elsewhere goes to the cursor, and a selection is itself.
    desk.put_on_clipboard("x\n");
    desk.keys("cmd-v");
    assert_eq!(desk.text(), "two\nox\nne\nthree");
    desk.keys("cmd-up shift-right cmd-c");
    assert_eq!(desk.copied().as_deref(), Some("t"));
    desk.keys("cmd-x");
    assert_eq!(desk.text(), "wo\nox\nne\nthree");
}

#[gpui_kit::test]
async fn several_lines_are_cut_and_pasted_at_once(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    let text = "a\nb\nc\nd";
    desk.type_text(text);
    desk.keys("cmd-up ctrl-shift-down cmd-x");
    assert_eq!(desk.text(), "c\nd");
    assert_eq!(desk.copied().as_deref(), Some("a\nb\n"));
    desk.keys("cmd-z");
    assert_eq!(desk.text(), text);
    desk.keys("cmd-up down down ctrl-shift-down cmd-v");
    assert_eq!(desk.text(), "a\nb\na\nc\nb\nd");
    desk.keys("cmd-z");
    assert_eq!(desk.text(), text);
}

#[gpui_kit::test]
async fn there_are_many_ways_to_several_cursors(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("one\ntwo\none");
    desk.keys("cmd-a cmd-shift-l");
    assert_eq!(desk.selections(), [8..11, 0..3, 4..7]);
    desk.keys("right");
    desk.type_text(";");
    assert_eq!(desk.text(), "one;\ntwo;\none;");
    desk.keys("escape cmd-up ctrl-cmd-g");
    desk.type_text("1");
    assert_eq!(desk.text(), "1;\ntwo;\n1;");
    desk.keys("escape cmd-up ctrl-shift-down ctrl-shift-down");
    assert_eq!(desk.selections().len(), 3);
    desk.keys("escape cmd-down ctrl-shift-up");
    assert_eq!(desk.selections().len(), 2);

    // ⌘-click adds one where nothing is selected yet.
    desk.keys("escape cmd-up");
    let at = desk.app.read_with(&desk.cx, |app, cx| {
        let editor = app.active_tab().editor().unwrap().read(cx);
        editor.row_bounds(1).unwrap().center()
    });
    for _ in 0..2 {
        desk.cx.simulate_click(at, Modifiers::command());
        desk.settle();
        assert_eq!(desk.selections(), [7..7, 0..0]);
    }
}

/// What a screen reader is told: the role, the name and the state of every
/// element, one on a line.
fn spoken(desk: &mut Desk) -> Vec<String> {
    desk.cx.update(|window, _| window.refresh());
    desk.settle();
    let json = desk.cx.update(|window, _| window.debug_a11y_tree_json());
    let tree: serde_json::Value = serde_json::from_str(&json.unwrap()).unwrap();
    let nodes = tree["nodes"].as_object().unwrap().values();
    nodes
        .map(|node| {
            let aria = &node["aria"];
            let text = |key: &str| aria[key].as_str().unwrap_or_default().to_owned();
            let mut line = format!("{} \"{}\"", text("role"), text("label"));
            for state in ["selected", "expanded", "toggled"] {
                if !aria[state].is_null() {
                    line += &format!(" {state}={}", aria[state]);
                }
            }
            line + &format!(" [{}]", node["element_id"].as_str().unwrap_or_default())
        })
        .collect()
}

#[gpui_kit::test]
async fn everything_has_a_name(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    std::fs::create_dir(desk.work().join("folder")).unwrap();
    desk.write("folder/deep.md", "deep");
    desk.write("top.md", "top");
    let work = desk.work();
    desk.open_paths(&[&work, &work.join("top.md")]);
    desk.type_text("changed");
    desk.keys("cmd-n");
    desk.type_text("# one\n\n- [ ] task");
    desk.flush();
    desk.cx.simulate_accessibility_activation();

    let mut seen = String::new();
    for keys in [
        "",
        "cmd-shift-e down",
        "escape cmd-\\",
        "cmd-f",
        "escape cmd-e",
        "cmd-p",
        "escape cmd-shift-f",
        "escape cmd-,",
    ] {
        desk.keys(keys);
        desk.wait();
        for line in spoken(&mut desk) {
            // The parts of a control that has a name, those of the component
            // without a way to give them one, and a status with nothing to
            // say.
            let within = [
                "Window",
                "TextRun",
                "TabList",
                "Document",
                "ListBox ",
                "Status",
                "RadioGroup",
            ];
            let is_part = within.iter().any(|role| line.starts_with(role))
                || line.starts_with("Dialog \"\"")
                || line.starts_with("TextInput \"\" [Name(\"input-state\")]");
            assert!(is_part || !line.contains(" \"\""), "{keys}: {line}");
            seen += &line;
            seen.push('\n');
        }
    }
    for line in [
        "Tab \"one\" selected=true",
        "Tab \"top.md, work, unsaved changes\" selected=false",
        "TreeItem \"work\" selected=false expanded=true",
        "TreeItem \"folder\" selected=false expanded=false",
        "ListItem \"one, Just now · 2 words\" selected=true",
        "Button \"Theme\"",
        "Button \"Language\"",
        "Label \"17 B\"",
        "Group \"Status\"",
        "Label \"Ln 3, Col 11\"",
        "ComboBox \"Editor font\"",
        "SpinButton \"Size\"",
        "TextInput \"Find\"",
        "TextInput \"Replace with\"",
        "Button \"Whole word\" toggled=",
        "Button \"Replace all\"",
    ] {
        assert!(seen.contains(line), "{line}");
    }
}

#[gpui_kit::test]
async fn a_screen_reader_follows_the_cursor_of_the_lists(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    for title in 1..=7 {
        desk.keys("cmd-n");
        desk.type_text(&format!("note {title}"));
        desk.flush();
    }
    desk.cx.simulate_accessibility_activation();
    let current = |desk: &mut Desk| {
        desk.cx.update(|window, _| window.refresh());
        desk.settle();
        let json = desk.cx.update(|window, _| window.debug_a11y_tree_json());
        let tree: serde_json::Value = serde_json::from_str(&json.unwrap()).unwrap();
        let id = tree["active_descendant_focus"].as_str().unwrap().to_owned();
        let label = tree["nodes"][&id]["aria"]["label"].as_str().unwrap();
        label.split(',').next().unwrap().to_owned()
    };
    desk.keys("cmd-shift-e");
    while current(&mut desk) != "note 7" {
        desk.keys("up");
    }
    // Five are listed; going on shows the others.
    desk.keys("down down down down");
    assert_eq!(current(&mut desk), "note 3");
    desk.keys("down down");
    assert_eq!(current(&mut desk), "note 1");
}

#[gpui_kit::test]
async fn the_same_keys_are_about_the_file_or_about_the_search(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.write("one.md", "Needle\n");
    let (one, work) = (desk.work().join("one.md"), desk.work());
    let other = desk.folder.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("two.md"), "needle\n").unwrap();
    let other = other.canonicalize().unwrap();
    desk.open_paths(&[&work, &other, &one]);
    let found = |desk: &mut Desk| {
        for _ in 0..20 {
            desk.wait();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        desk.app.read_with(&desk.cx, |app, cx| {
            app.search.as_ref().unwrap().read(cx).found_files()
        })
    };

    desk.keys("alt-cmd-c");
    let copied = desk.cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), one.to_str());
    desk.keys("alt-cmd-o");
    assert_eq!(desk.cx.opened_path(), Some(one));

    desk.keys("cmd-shift-f");
    desk.type_text("needle");
    assert_eq!(found(&mut desk), ["one.md", "two.md"]);
    desk.keys("alt-cmd-c");
    assert_eq!(found(&mut desk), ["two.md"]);
    desk.keys("alt-cmd-c alt-cmd-w");
    assert_eq!(found(&mut desk), ["one.md"]);
    desk.keys("alt-cmd-w escape");
    assert_eq!(desk.titles().len(), 2);

    // Up in the order of the workspaces.
    let roots = |desk: &mut Desk| {
        let config = config::path(&desk.folder.path().join("data"));
        Config::load(&config).workspaces
    };
    assert_eq!(roots(&mut desk), [work.clone(), other.clone()]);
    desk.keys("cmd-shift-e down alt-up");
    assert_eq!(roots(&mut desk), [other, work]);
}

#[gpui_kit::test]
async fn commands_wait_while_the_settings_are_open(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx).await;
    desk.type_text("one");
    desk.keys("cmd-n");
    desk.type_text("two");
    desk.keys("cmd-,");
    desk.wait();
    desk.keys("cmd-w");
    assert_eq!(desk.titles(), ["one", "two"]);
    desk.keys("cmd-, escape");
    desk.type_text("!");
    assert_eq!(desk.text(), "two!");
}
