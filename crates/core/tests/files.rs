//! Files in a workspace that other programs change too, on real
//! files.

use std::path::{Path, PathBuf};

use kotoba_note_core::disk::{Disk, LineMap, compare};
use kotoba_note_core::files::{self, MAX_EDIT_BYTES, NotEditable, TextFile, Unit, size};
use kotoba_note_core::save::{Outcome, save_mine, save_text};
use tempfile::TempDir;

/// A folder with these files. It is not a git repository.
fn folder(files: &[(&str, &str)]) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    for (name, text) in files {
        write(&folder.path().join(name), text);
    }
    folder
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn open(path: &Path) -> TextFile {
    files::open(path).unwrap().unwrap()
}

fn look(path: &Path, base: &TextFile, edited: &str) -> Disk {
    compare(base, edited, files::open(path).unwrap())
}

const TEXT: &str = "one\ntwo\nthree\nfour\nfive\n";

fn opened() -> (TempDir, PathBuf, TextFile) {
    let folder = folder(&[("plan.md", TEXT)]);
    let path = folder.path().join("plan.md");
    let base = open(&path);
    assert_eq!(look(&path, &base, TEXT), Disk::Unchanged);
    (folder, path, base)
}

// The table "When the file changes on disk"

#[test]
fn without_edits_it_reloads_and_the_cursor_stays_on_its_line() {
    let (_folder, path, base) = opened();
    let changed = "zero\none\ntwo\nthree\nFOUR\nfive\n";
    write(&path, changed);
    let Disk::Reload(file) = look(&path, &base, TEXT) else {
        panic!("not reloaded")
    };
    assert_eq!(file.text, changed);
    let map = LineMap::new(TEXT, changed);
    let lines: Vec<usize> = (0..6).map(|line| map.line(line)).collect();
    assert_eq!(lines, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn edits_elsewhere_are_merged_when_saving() {
    let (_folder, path, base) = opened();
    let mine = TEXT.replace("two", "TWO");
    write(&path, &TEXT.replace("five", "FIVE"));
    assert_eq!(look(&path, &base, &mine), Disk::Merges);
    let both = "one\nTWO\nthree\nfour\nFIVE\n";
    let Outcome::Saved { file, merged } = save_text(&path, &base, &mine).unwrap() else {
        panic!("not saved")
    };
    assert!(merged);
    assert_eq!(file.text, both);
    assert_eq!(read(&path), both);
}

#[test]
fn edits_to_the_same_lines_wait_for_a_choice() {
    let (_folder, path, base) = opened();
    let mine = TEXT.replace("two", "mine").replace("five", "mine");
    let theirs = TEXT.replace("two", "theirs").replace("five", "theirs");
    write(&path, &theirs);
    assert_eq!(look(&path, &base, &mine), Disk::Conflicts(2));
    assert_eq!(
        save_text(&path, &base, &mine).unwrap(),
        Outcome::Undecided(Disk::Conflicts(2))
    );
    assert_eq!(read(&path), theirs);

    // "Save my version".
    let file = save_mine(&path, &base, &mine).unwrap();
    assert_eq!(read(&path), mine);
    assert_eq!(look(&path, &file, &mine), Disk::Unchanged);
}

#[test]
fn a_deleted_file_is_noticed_and_saving_writes_it_again() {
    let (folder, path, base) = opened();
    std::fs::remove_file(&path).unwrap();
    // The tab closes without edits, and stays with them; the app decides.
    assert_eq!(look(&path, &base, TEXT), Disk::Deleted);
    let mine = TEXT.replace("two", "TWO");
    assert_eq!(look(&path, &base, &mine), Disk::Deleted);
    // Even when its folder is gone.
    std::fs::remove_dir(folder.path()).unwrap();
    assert!(matches!(
        save_text(&path, &base, &mine).unwrap(),
        Outcome::Saved { merged: false, .. }
    ));
    assert_eq!(read(&path), mine);
}

#[test]
fn edits_that_are_already_on_disk_are_not_unsaved() {
    let (_folder, path, base) = opened();
    let mine = TEXT.replace("two", "TWO");
    // Stopped between saving and clearing the cache.
    write(&path, &mine);
    assert!(matches!(look(&path, &base, &mine), Disk::Reload(_)));
    // The same after a save that merged.
    write(&path, &mine.replace("five", "FIVE"));
    assert!(matches!(look(&path, &base, &mine), Disk::Reload(_)));
}

#[test]
fn a_file_that_stopped_being_text_is_not_overwritten() {
    let (_folder, path, base) = opened();
    std::fs::write(&path, [0, 1, 2]).unwrap();
    let mine = TEXT.replace("two", "TWO");
    let undecided = Disk::NotEditable(NotEditable::Binary);
    assert_eq!(look(&path, &base, &mine), undecided);
    assert_eq!(
        save_text(&path, &base, &mine).unwrap(),
        Outcome::Undecided(undecided)
    );
    assert_eq!(std::fs::read(&path).unwrap(), [0, 1, 2]);
}

// Line endings

#[test]
fn a_crlf_file_stays_one_also_when_merged() {
    let (_folder, path, _) = opened();
    write(&path, &TEXT.replace('\n', "\r\n"));
    let base = open(&path);
    assert_eq!((base.text.as_str(), base.crlf), (TEXT, true));
    let mine = TEXT.replace("two", "TWO");
    save_text(&path, &base, &mine).unwrap();
    assert_eq!(read(&path), "one\r\nTWO\r\nthree\r\nfour\r\nfive\r\n");

    write(&path, "one\r\ntwo\r\nthree\r\nfour\r\nFIVE\r\n");
    save_text(&path, &base, &mine).unwrap();
    assert_eq!(read(&path), "one\r\nTWO\r\nthree\r\nfour\r\nFIVE\r\n");
}

#[test]
fn new_line_endings_on_disk_are_not_a_conflict() {
    let (_folder, path, base) = opened();
    write(&path, &TEXT.replace('\n', "\r\n"));
    let mine = TEXT.replace("two", "TWO");
    assert!(matches!(
        save_text(&path, &base, &mine).unwrap(),
        Outcome::Saved { .. }
    ));
    assert_eq!(read(&path), mine.replace('\n', "\r\n"));
}

#[test]
fn only_plain_text_is_edited() {
    let folder = folder(&[("mixed.txt", "a\r\nb\n"), ("old-mac.txt", "a\rb\r")]);
    let root = folder.path();
    std::fs::write(root.join("image.png"), [0x89, b'P', b'N', b'G', 0, 1]).unwrap();
    std::fs::write(root.join("latin1.txt"), [b'c', b'a', b'f', 0xe9]).unwrap();
    std::fs::write(
        root.join("big.txt"),
        vec![b'x'; MAX_EDIT_BYTES as usize + 1],
    )
    .unwrap();
    for (name, reason) in [
        ("mixed.txt", NotEditable::MixedLineEndings),
        ("old-mac.txt", NotEditable::MixedLineEndings),
        ("image.png", NotEditable::Binary),
        ("latin1.txt", NotEditable::Binary),
        ("big.txt", NotEditable::TooLarge(MAX_EDIT_BYTES + 1)),
        ("nothing.txt", NotEditable::Missing),
        ("mixed.txt/below-a-file", NotEditable::Missing),
        ("", NotEditable::Directory),
    ] {
        assert_eq!(
            files::open(&root.join(name)).unwrap(),
            Err(reason),
            "{name}"
        );
    }
}

// The cursor

#[test]
fn a_cursor_on_a_line_that_is_gone_stays_near() {
    let map = LineMap::new(TEXT, "one\nfive\n");
    assert_eq!(map.line(0), 0);
    assert!(map.line(2) <= 1);
    assert_eq!(map.line(4), 1);
    let emptied = LineMap::new(TEXT, "");
    assert_eq!(emptied.line(3), 0);
    let filled = LineMap::new("", TEXT);
    assert!(filled.line(0) <= 5);
}

// The tree

fn names(root: &Path, directory: &str, show_ignored: bool) -> Vec<String> {
    files::list(root, directory, show_ignored)
        .unwrap()
        .into_iter()
        .map(|entry| {
            let folder = if entry.is_dir { "/" } else { "" };
            let ignored = if entry.ignored { "*" } else { "" };
            format!("{}{folder}{ignored}", entry.relative)
        })
        .collect()
}

#[test]
fn folders_come_first_and_ignored_files_only_when_asked_for() {
    let folder = folder(&[
        (".gitignore", "target/\n*.log\n.env\n"),
        (".git/HEAD", ""),
        ("README.md", ""),
        ("b.rs", ""),
        ("A.rs", ""),
        (".env", ""),
        ("debug.log", ""),
        ("src/main.rs", ""),
        ("src/nested/deep.rs", ""),
        ("src/trace.log", ""),
        ("target/out.bin", ""),
    ]);
    let root = folder.path();
    assert_eq!(
        names(root, "", false),
        ["src/", ".gitignore", "A.rs", "b.rs", "README.md"]
    );
    assert_eq!(
        names(root, "", true),
        [
            "src/",
            "target/*",
            ".env*",
            ".gitignore",
            "A.rs",
            "b.rs",
            "debug.log*",
            "README.md"
        ]
    );
    // The rules at the top hold further down.
    assert_eq!(names(root, "src", false), ["src/nested/", "src/main.rs"]);
    assert_eq!(
        files::all(root, 100),
        [
            ".gitignore",
            "A.rs",
            "README.md",
            "b.rs",
            "src/main.rs",
            "src/nested/deep.rs"
        ]
    );
    assert_eq!(files::all(root, 2).len(), 2);
}

#[test]
fn paths_cannot_leave_the_workspace() {
    let folder = folder(&[]);
    let root = folder.path();
    for outside in ["..", "../other", "src/../../x", "/etc"] {
        assert!(files::resolve(root, outside).is_err(), "{outside}");
        assert!(files::list(root, outside, true).is_err(), "{outside}");
    }
    assert_eq!(files::resolve(root, "src/a").unwrap(), root.join("src/a"));
}

// File actions

#[test]
fn new_files_and_new_names_never_replace_anything() {
    let folder = folder(&[("a.md", "a"), ("b.md", "b")]);
    let root = folder.path();
    assert!(files::create_file(root, "a.md").is_err());
    assert!(files::create_folder(root, "a.md").is_err());
    assert!(files::rename(&root.join("a.md"), "b.md").is_err());
    assert_eq!(
        (read(&root.join("a.md")), read(&root.join("b.md"))),
        ("a".into(), "b".into())
    );

    assert_eq!(files::create_file(root, "c.md").unwrap(), root.join("c.md"));
    assert_eq!(files::create_folder(root, "d").unwrap(), root.join("d"));
    assert_eq!(
        files::rename(&root.join("a.md"), "e.md").unwrap(),
        root.join("e.md")
    );
    assert_eq!(read(&root.join("e.md")), "a");
}

#[test]
fn the_case_of_a_name_can_change() {
    let folder = folder(&[("readme.md", "text")]);
    let root = folder.path();
    files::rename(&root.join("readme.md"), "README.md").unwrap();
    assert_eq!(names(root, "", false), ["README.md"]);
}

#[test]
fn a_name_is_not_a_path() {
    let folder = folder(&[("a.md", "")]);
    for name in ["", " ", ".", "..", "x/y", "../x"] {
        assert!(files::create_file(folder.path(), name).is_err(), "{name:?}");
        assert!(
            files::rename(&folder.path().join("a.md"), name).is_err(),
            "{name:?}"
        );
    }
}

/// Finder may hand over the kana ば as は and a mark. The file is the same,
/// and so should its path be.
#[test]
fn a_name_has_one_spelling_after_canonicalizing() {
    let folder = folder(&[("ことば.md", "")]);
    let root = std::fs::canonicalize(folder.path()).unwrap();
    let decomposed = root.join("ことは\u{3099}.md");
    assert_eq!(
        std::fs::canonicalize(decomposed).unwrap(),
        root.join("ことば.md")
    );
}

#[test]
fn a_size_has_the_unit_that_reads_best() {
    const KB: u64 = 1024;
    for (bytes, amount, unit) in [
        (0, "0", Unit::Bytes),
        (812, "812", Unit::Bytes),
        (999, "999", Unit::Bytes),
        (1000, "1.0", Unit::Kilobytes),
        (KB, "1.0", Unit::Kilobytes),
        (12_700, "12.4", Unit::Kilobytes),
        (128 * KB, "128", Unit::Kilobytes),
        (999 * KB, "999", Unit::Kilobytes),
        (KB * KB - 1, "1.0", Unit::Megabytes),
        (MAX_EDIT_BYTES, "4.0", Unit::Megabytes),
        (3 * KB * KB * KB / 2, "1.5", Unit::Gigabytes),
        (5000 * KB * KB * KB, "5000", Unit::Gigabytes),
    ] {
        assert_eq!(size(bytes), (amount.to_owned(), unit), "{bytes}");
    }
}

#[test]
fn the_size_counts_the_line_ends_of_the_file() {
    for text in ["", "one", "one\r\ntwo\r\n", "one\ntwo\n", "日本語\r\n"] {
        let file = TextFile::from_disk(text).unwrap();
        let newlines = file.text.matches('\n').count();
        let size = file.size_with(file.text.len(), newlines);
        assert_eq!(size, text.len() as u64, "{text:?}");
    }
}
