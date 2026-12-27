//! Watching, with real file events.

use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use kotoba_note_core::save;
use kotoba_note_core::watch::{Change, Root, WatchOptions, Watcher};
use tempfile::TempDir;

/// The system may take its time to deliver events.
const ARRIVES_WITHIN: Duration = Duration::from_secs(5);
const STAYS_QUIET_FOR: Duration = Duration::from_millis(1000);

fn watch(roots: &[(&Path, bool)]) -> (Watcher, Receiver<Change>) {
    let (sender, receiver) = mpsc::channel();
    let options = WatchOptions {
        quiet: Duration::from_millis(150),
        longest_wait: Duration::from_secs(1),
    };
    let mut watcher = Watcher::new(options, move |change| {
        let _ = sender.send(change);
    })
    .unwrap();
    watcher.set(
        roots
            .iter()
            .map(|(path, deep)| Root {
                path: path.to_path_buf(),
                deep: *deep,
            })
            .collect(),
    );
    // Events from before may still arrive.
    std::thread::sleep(Duration::from_millis(500));
    while receiver.try_recv().is_ok() {}
    (watcher, receiver)
}

fn folder() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(folder.path().join("src")).unwrap();
    std::fs::create_dir_all(folder.path().join(".git")).unwrap();
    folder
}

#[test]
fn a_burst_is_one_notice_with_the_paths_as_they_were_given() {
    let folder = folder();
    let root = folder.path();
    let (_watcher, changes) = watch(&[(root, true)]);
    std::fs::write(root.join(".git/index"), "x").unwrap();
    std::fs::write(root.join("src/a.rs"), "a").unwrap();
    save::write(&root.join("src/b.rs"), "b").unwrap();
    let change = changes.recv_timeout(ARRIVES_WITHIN).unwrap();
    assert_eq!(change.root, root);
    assert!(change.paths.contains(&root.join("src/a.rs")), "{change:?}");
    assert!(change.paths.contains(&root.join("src/b.rs")), "{change:?}");
    for path in &change.paths {
        let path = path.to_string_lossy();
        assert!(
            !path.contains(".git") && !path.contains(".kotoba-note-"),
            "{path}"
        );
    }
    assert!(changes.recv_timeout(STAYS_QUIET_FOR).is_err());
}

#[test]
fn folders_can_come_and_go() {
    let (one, two) = (folder(), folder());
    let gone = one.path().join("not there");
    let (mut watcher, changes) = watch(&[(&gone, true), (one.path(), true)]);
    assert_eq!(watcher.roots().len(), 1);

    watcher.set(vec![Root {
        path: two.path().into(),
        deep: false,
    }]);
    std::thread::sleep(Duration::from_millis(500));
    while changes.try_recv().is_ok() {}
    std::fs::write(one.path().join("a.md"), "a").unwrap();
    std::fs::write(two.path().join("src/deep.md"), "a").unwrap();
    assert!(changes.recv_timeout(STAYS_QUIET_FOR).is_err());
    std::fs::write(two.path().join("a.md"), "a").unwrap();
    let change = changes.recv_timeout(ARRIVES_WITHIN).unwrap();
    assert_eq!(change.root, two.path());
}
