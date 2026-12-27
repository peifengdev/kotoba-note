//! Moving the notes folder: no note is lost, whatever is in the way.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime};

use kotoba_note_core::autosave::{Autosave, Event};
use kotoba_note_core::cache::Cache;
use kotoba_note_core::config::{self, Config};
use kotoba_note_core::notes::{NoteId, Notes};
use tempfile::TempDir;

/// A folder with this many notes, each edited an hour after the one before.
fn folder_with(count: usize) -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let from = folder.path().join("notes");
    std::fs::create_dir(&from).unwrap();
    for ix in 0..count {
        let path = from.join(format!("{ix:03}.md"));
        std::fs::write(&path, format!("# Note {ix}\n")).unwrap();
        let edited = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + 3600 * ix as u64);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(edited).unwrap();
    }
    (folder, from)
}

fn files(folder: &Path) -> BTreeMap<String, String> {
    let entries = std::fs::read_dir(folder).unwrap().map(Result::unwrap);
    entries
        .map(|entry| {
            let name = entry.file_name().into_string().unwrap();
            (name, std::fs::read_to_string(entry.path()).unwrap())
        })
        .collect()
}

fn id(name: &str) -> NoteId {
    NoteId::from_name(name).unwrap()
}

#[test]
fn a_hundred_notes_move_and_none_is_lost() {
    let (folder, from) = folder_with(100);
    let to = folder.path().join("new/place");
    let config = folder.path().join("config.toml");
    let notes = Arc::new(Notes::new(from.clone()));
    let (sender, events) = channel();
    let autosave = Autosave::start(
        notes.clone(),
        Arc::new(Cache::new(folder.path())),
        folder.path().join("session.json"),
        move |event| {
            let _ = sender.send(event);
        },
    );
    let mut expected = files(&from);
    let order = notes.list().unwrap();

    // Two edits that are not written yet: to a note, and a new one.
    notes.read(&id("007")).unwrap();
    notes.read(&id("008")).unwrap();
    autosave.edit(id("007"), || "changed".into());
    autosave.edit(id("new"), || "brand new".into());
    expected.insert("007.md".into(), "changed".into());
    expected.insert("new.md".into(), "brand new".into());
    let keep = {
        let (config, to) = (config.clone(), to.clone());
        move || config::save_notes_folder(&config, Some(&to))
    };
    autosave.change_folder(to.clone(), true, keep);
    // Typed while they move.
    autosave.edit(id("008"), || "typed meanwhile".into());
    assert!(autosave.flush().is_empty());
    expected.insert("008.md".into(), "typed meanwhile".into());

    assert_eq!(files(&to), expected);
    assert!(files(&from).is_empty());
    assert_eq!(Config::load(&config).notes_folder, Some(to));
    // The times of the last edits are the same, and with them the order.
    let untouched = |list: Vec<kotoba_note_core::notes::Summary>| -> Vec<_> {
        let list = list.into_iter().map(|note| (note.id, note.edited));
        list.filter(|(note, _)| !["007", "008", "new"].contains(&note.as_str()))
            .collect()
    };
    assert_eq!(untouched(notes.list().unwrap()), untouched(order));
    let changed = events
        .try_iter()
        .any(|event| matches!(event, Event::FolderChanged(Ok(()))));
    assert!(changed);
}

#[test]
fn notes_with_the_same_name_are_both_kept() {
    let (folder, from) = folder_with(3);
    let to = folder.path().join("synced");
    std::fs::create_dir(&to).unwrap();
    std::fs::write(to.join("001.md"), "another note").unwrap();
    std::fs::write(to.join("002.md"), "# Note 2\n").unwrap();
    std::fs::write(to.join("picture.png"), "not a note").unwrap();

    let notes = Notes::new(from.clone());
    notes.change_folder(to.clone(), true, || Ok(())).unwrap();
    let there = files(&to);
    assert_eq!(there["000.md"], "# Note 0\n");
    assert_eq!(there["001.md"], "# Note 1\n");
    assert_eq!(there["001-2.md"], "another note");
    assert_eq!(there["002.md"], "# Note 2\n");
    assert_eq!(there.len(), 5);
    // The same text was there already; the original is not deleted.
    assert_eq!(files(&from).into_keys().collect::<Vec<_>>(), ["002.md"]);
}

#[test]
fn notes_can_stay_where_they_are() {
    let (folder, from) = folder_with(3);
    let to = folder.path().join("empty");
    let notes = Notes::new(from.clone());
    notes.change_folder(to.clone(), false, || Ok(())).unwrap();
    assert_eq!(files(&from).len(), 3);
    assert!(notes.list().unwrap().is_empty());
    // And back again.
    notes.change_folder(from.clone(), true, || Ok(())).unwrap();
    assert_eq!(notes.list().unwrap().len(), 3);
}

#[test]
fn a_failure_puts_everything_back() {
    let (folder, from) = folder_with(20);
    let to = folder.path().join("other");
    std::fs::create_dir(&to).unwrap();
    std::fs::write(to.join("005.md"), "another note").unwrap();
    let (before, there) = (files(&from), files(&to));
    let notes = Notes::new(from.clone());

    // The choice cannot be written down.
    let nowhere = Path::new("/no/such/config.toml");
    let failed = notes.change_folder(to.clone(), true, || {
        config::save_notes_folder(nowhere, Some(&to))
    });
    assert!(failed.is_err());
    assert_eq!((files(&from), files(&to)), (before.clone(), there.clone()));
    assert_eq!(notes.path(&id("001")), from.join("001.md"));

    // The folder cannot be written to.
    std::fs::set_permissions(&to, PermissionsExt::from_mode(0o500)).unwrap();
    let failed = notes.change_folder(to.clone(), true, || Ok(()));
    std::fs::set_permissions(&to, PermissionsExt::from_mode(0o700)).unwrap();
    assert!(failed.is_err());
    assert_eq!((files(&from), files(&to)), (before, there));
}

/// A link is copied, as every note is between two disks.
#[test]
fn a_failure_takes_copies_back_too() {
    let (folder, from) = folder_with(2);
    std::fs::write(folder.path().join("elsewhere.md"), "linked").unwrap();
    std::os::unix::fs::symlink("../elsewhere.md", from.join("link.md")).unwrap();
    let to = folder.path().join("other");
    let notes = Notes::new(from.clone());
    let before = files(&from);
    let failed = notes.change_folder(to.clone(), true, || {
        assert_eq!(files(&to), before);
        config::save_notes_folder(Path::new("/no/such/config.toml"), None)
    });
    assert!(failed.is_err());
    assert_eq!(files(&from), before);
    assert!(from.join("link.md").is_symlink());
    assert!(files(&to).is_empty());
}

#[test]
fn the_same_folder_by_another_name_changes_nothing() {
    let (folder, from) = folder_with(2);
    let link = folder.path().join("link");
    std::os::unix::fs::symlink(&from, &link).unwrap();
    let notes = Notes::new(from.clone());
    notes.change_folder(link, true, || Ok(())).unwrap();
    assert_eq!(files(&from).len(), 2);
    assert_eq!(notes.list().unwrap().len(), 2);
}
