//! The promise that nothing typed is lost, checked with a real process that is
//! really killed.

use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use jiff::ZonedDateTime;
use kotoba_note_core::Item;
use kotoba_note_core::autosave::{Autosave, Event};
use kotoba_note_core::cache::Cache;
use kotoba_note_core::files::TextFile;
use kotoba_note_core::notes::{NoteId, Notes};
use kotoba_note_core::session::{self, Session, Tab};

const FOLDER: &str = "AUTOSAVE_TEST_FOLDER";

fn start(folder: &Path) -> (Autosave, Arc<Notes>, Receiver<Event>) {
    let notes = Arc::new(Notes::new(folder.join("notes")));
    let (sender, events) = channel();
    let autosave = Autosave::start(
        notes.clone(),
        Arc::new(Cache::new(folder)),
        session::path(folder),
        move |event| {
            let _ = sender.send(event);
        },
    );
    (autosave, notes, events)
}

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(10)).unwrap()
}

fn note_id(name: &str) -> NoteId {
    NoteId::from_name(name).unwrap()
}

/// Runs one of the `as_a_child` tests below in a process of its own and waits
/// until it says it has started.
fn child(name: &str, folder: &Path) -> Child {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(FOLDER, folder)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(
        lines
            .map_while(Result::ok)
            .any(|line| line.contains("ready"))
    );
    child
}

fn child_folder() -> Option<PathBuf> {
    std::env::var_os(FOLDER).map(PathBuf::from)
}

fn base_file() -> TextFile {
    TextFile {
        text: "one\ntwo\n".into(),
        crlf: false,
    }
}

fn base() -> Arc<TextFile> {
    Arc::new(base_file())
}

fn pause(milliseconds: u64) {
    std::thread::sleep(Duration::from_millis(milliseconds));
}

#[test]
fn types_as_a_child() {
    let Some(folder) = child_folder() else { return };
    let (autosave, _, _events) = start(&folder);
    let id = note_id("20261227-161502");
    autosave.edit_file(folder.join("plan.md"), base(), || "one\nzwei\n".to_owned());
    let mut text = String::new();
    for word in ["# Kept\n\n", "typed ", "just ", "before ", "the ", "end"] {
        text.push_str(word);
        let text = text.clone();
        autosave.edit(id.clone(), move || text);
        pause(20);
    }
    autosave.session(Session {
        tabs: vec![Tab {
            item: Item::Note(id.clone()),
            title: None,
            selection: (4, 4),
            reversed: false,
            scroll: 0.,
            empty: false,
            mode: Default::default(),
            reading: None,
        }],
        ..Default::default()
    });
    println!("ready");
    pause(60_000);
}

#[test]
fn text_typed_a_second_before_a_kill_is_there() {
    let folder = tempfile::tempdir().unwrap();
    let mut child = child("types_as_a_child", folder.path());
    pause(1000);
    child.kill().unwrap();
    child.wait().unwrap();

    let notes = Notes::new(folder.path().join("notes"));
    let session = Session::load(&session::path(folder.path()));
    assert_eq!(session.tabs.len(), 1);
    assert_eq!(
        notes.read(session.tabs[0].item.note().unwrap()).unwrap(),
        "# Kept\n\ntyped just before the end"
    );
    // The edits to a file are in the cache. The file itself was not saved.
    let file = folder.path().join("plan.md");
    let edit = Cache::new(folder.path()).read(&file).unwrap();
    assert_eq!(
        (edit.base, edit.edited),
        (base_file(), "one\nzwei\n".into())
    );
    assert!(!file.exists());
}

fn whole_text(letter: char) -> String {
    letter.to_string().repeat(300_000)
}

#[test]
fn writes_without_stopping_as_a_child() {
    let Some(folder) = child_folder() else { return };
    let (autosave, _, _events) = start(&folder);
    let id = note_id("20261227-161502");
    for (count, letter) in ('a'..='z').cycle().enumerate() {
        autosave.edit(id.clone(), move || whole_text(letter));
        assert!(autosave.flush().is_empty());
        if count == 0 {
            println!("ready");
        }
    }
}

#[test]
fn a_kill_during_a_write_never_leaves_half_a_note() {
    for round in 0..15 {
        let folder = tempfile::tempdir().unwrap();
        let mut child = child("writes_without_stopping_as_a_child", folder.path());
        pause(3 + round * 7);
        child.kill().unwrap();
        child.wait().unwrap();

        let notes = Notes::new(folder.path().join("notes"));
        let text = notes.read(&note_id("20261227-161502")).unwrap();
        let letter = text.chars().next().unwrap();
        assert!(text == whole_text(letter), "round {round}: mixed or cut");
        // The temporary file is not taken for a note.
        assert_eq!(notes.list().unwrap().len(), 1);
    }
}

#[test]
fn only_the_latest_text_is_written_and_reported() {
    let folder = tempfile::tempdir().unwrap();
    let (autosave, notes, events) = start(folder.path());
    let id = notes.new_id(&ZonedDateTime::now());
    for text in ["one", "one two", "one two three"] {
        autosave.edit(id.clone(), move || text.to_owned());
    }
    let Event::Saved(summary) = next(&events) else {
        panic!("not saved")
    };
    assert_eq!((summary.id, summary.length.words), (id.clone(), 3));
    assert_eq!(notes.read(&id).unwrap(), "one two three");
    assert!(events.recv_timeout(Duration::from_millis(600)).is_err());
}

#[test]
fn closing_an_empty_note_leaves_no_file() {
    let folder = tempfile::tempdir().unwrap();
    let (autosave, notes, events) = start(folder.path());
    let id = notes.new_id(&ZonedDateTime::now());
    autosave.edit(id.clone(), || "typed".to_owned());
    autosave.flush();
    assert!(matches!(next(&events), Event::Saved(_)));
    autosave.edit(id.clone(), || "\n".to_owned());
    autosave.closed(id.clone());
    assert!(matches!(next(&events), Event::Saved(_)));
    assert!(matches!(next(&events), Event::Removed(removed) if removed == id));
    assert!(!notes.path(&id).exists());
}

#[test]
fn dropping_it_writes_what_is_left() {
    let folder = tempfile::tempdir().unwrap();
    let (autosave, notes, _events) = start(folder.path());
    let id = notes.new_id(&ZonedDateTime::now());
    autosave.edit(id.clone(), || "last words".to_owned());
    drop(autosave);
    assert_eq!(notes.read(&id).unwrap(), "last words");
}

#[test]
fn a_failed_write_is_reported_and_tried_again() {
    let folder = tempfile::tempdir().unwrap();
    // A file where the notes folder should be.
    let blocked = folder.path().join("notes");
    std::fs::write(&blocked, "").unwrap();
    let (autosave, notes, events) = start(folder.path());
    let id = notes.new_id(&ZonedDateTime::now());
    autosave.edit(id.clone(), || "kept".to_owned());
    assert_eq!(autosave.flush().len(), 1);

    std::fs::remove_file(&blocked).unwrap();
    assert!(matches!(next(&events), Event::Saved(_)));
    assert_eq!(notes.read(&id).unwrap(), "kept");
}

#[test]
fn edits_to_a_file_are_kept_until_they_are_saved() {
    let folder = tempfile::tempdir().unwrap();
    let (autosave, _, events) = start(folder.path());
    let cache = Cache::new(folder.path());
    let file = PathBuf::from("/w/a.md");
    autosave.edit_file(file.clone(), base(), || "edited".to_owned());
    assert!(matches!(next(&events), Event::Kept(path) if path == file));
    assert_eq!(cache.read(&file).unwrap().edited, "edited");

    // What was still waiting to be written goes as well.
    autosave.edit_file(file.clone(), base(), || "edited more".to_owned());
    autosave.forget_file(file.clone());
    autosave.flush();
    assert!(!cache.contains(&file));
}

#[test]
fn edits_follow_a_renamed_folder_whether_written_or_waiting() {
    let folder = tempfile::tempdir().unwrap();
    let (autosave, _, _events) = start(folder.path());
    let cache = Cache::new(folder.path());
    autosave.edit_file("/w/old/a.md".into(), base(), || "a".to_owned());
    autosave.flush();
    autosave.edit_file("/w/old/b.md".into(), base(), || "b".to_owned());
    autosave.renamed("/w/old".into(), "/w/new".into());
    autosave.flush();
    assert_eq!(cache.read(Path::new("/w/new/a.md")).unwrap().edited, "a");
    assert_eq!(cache.read(Path::new("/w/new/b.md")).unwrap().edited, "b");
    assert_eq!(cache.files().len(), 2);
}
