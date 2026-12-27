//! Search in real folders: ignored files, the order, the limits, and stopping.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use kotoba_note_core::search::{FileMatches, Limits, Matcher, Query, Totals};
use tempfile::TempDir;

fn folder(files: &[(&str, &str)]) -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    for (name, text) in files {
        write(&folder.path().join(name), text.as_bytes());
    }
    folder
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn search(text: &str, roots: &[PathBuf], limits: &Limits) -> (Vec<FileMatches>, Totals) {
    let query = Query {
        text: text.to_owned(),
        ..Default::default()
    };
    let mut found = Vec::new();
    let matcher = Matcher::new(&query).unwrap();
    let totals = matcher.search_files(roots, limits, &AtomicBool::new(false), |file| {
        found.push(file);
    });
    (found, totals)
}

fn paths(found: &[FileMatches]) -> Vec<&str> {
    found.iter().map(|file| file.path.as_str()).collect()
}

#[test]
fn ignored_and_binary_files_are_left_out() {
    let folder = folder(&[
        (".gitignore", "target/\n*.log\n"),
        ("src/session.rs", "const GRACE: u64 = 120;\nfn other() {}\n"),
        (
            "src/token.rs",
            "use crate::GRACE;\n\nlet end = exp + GRACE;\n",
        ),
        (".github/ci.yml", "env:\n  GRACE: 5\n"),
        ("target/debug/out.txt", "GRACE in build output\n"),
        ("debug.log", "GRACE logged\n"),
        (".git/config", "grace\n"),
    ]);
    write(&folder.path().join("image.bin"), b"GRACE\0\x01\x02");
    write(&folder.path().join("latin.txt"), b"grace caf\xe9");

    let roots = [folder.path().to_path_buf()];
    let (found, totals) = search("grace", &roots, &Limits::default());
    assert_eq!(
        paths(&found),
        [".github/ci.yml", "src/session.rs", "src/token.rs"]
    );
    let lines: Vec<usize> = found[2].matches.iter().map(|found| found.line).collect();
    assert_eq!(lines, [0, 2]);
    assert_eq!((totals.files, totals.matches, totals.more), (3, 4, false));
}

#[test]
fn a_workspace_in_another_is_searched_once() {
    let folder = folder(&[("a.md", "word"), ("inner/b.md", "word")]);
    let outer = folder.path().to_path_buf();
    let inner = outer.join("inner");
    let (found, _) = search("word", &[outer.clone(), inner.clone()], &Limits::default());
    assert_eq!(paths(&found), ["a.md", "b.md"]);
    assert_eq!(found[1].root, inner);
    let (found, _) = search("word", &[outer], &Limits::default());
    assert_eq!(paths(&found), ["a.md", "inner/b.md"]);
}

#[test]
fn the_order_is_that_of_the_names_and_the_limits_hold() {
    let folder = tempfile::tempdir().unwrap();
    for ix in 0..300 {
        let path = folder.path().join(format!("{}/{ix:03}.txt", ix / 100));
        // The first ones take longest.
        let text = "needle\n".repeat(10) + &"filler\n".repeat(3000 - ix * 10);
        write(&path, text.as_bytes());
    }
    let roots = [folder.path().to_path_buf()];
    let limits = Limits {
        matches: 50,
        matches_per_file: 4,
    };
    let (found, totals) = search("needle", &roots, &limits);
    let expected: Vec<String> = (0..13).map(|ix| format!("0/{ix:03}.txt")).collect();
    assert_eq!(paths(&found), expected);
    assert_eq!(found[12].matches.len(), 2);
    assert_eq!((totals.matches, totals.more), (50, true));

    let (found, totals) = search(
        "needle",
        &roots,
        &Limits {
            matches: 5000,
            ..Default::default()
        },
    );
    assert_eq!(found.len(), 300);
    assert!(found.is_sorted_by_key(|file| file.path.clone()));
    assert!(!totals.more);
}

#[test]
fn a_cancelled_search_stops() {
    let folder = tempfile::tempdir().unwrap();
    for ix in 0..3000 {
        write(&folder.path().join(format!("{ix:04}.txt")), b"needle\n");
    }
    let roots = [folder.path().to_path_buf()];
    let query = Query {
        text: "needle".into(),
        ..Default::default()
    };
    let matcher = Matcher::new(&query).unwrap();
    let cancelled = AtomicBool::new(false);
    let mut count = 0;
    let limits = Limits {
        matches: usize::MAX,
        matches_per_file: 10,
    };
    matcher.search_files(&roots, &limits, &cancelled, |_| {
        count += 1;
        cancelled.store(true, Ordering::Relaxed);
    });
    assert_eq!(count, 1);
}

/// First results within 200 ms. `cargo test --release -- --ignored` runs it.
#[test]
#[ignore = "measures time"]
fn the_first_results_among_10_000_files_come_quickly() {
    let folder = tempfile::tempdir().unwrap();
    let filler = "some text in a line of a file\n".repeat(200);
    for ix in 0..10_000 {
        let path = folder.path().join(format!("{:03}/{ix}.txt", ix / 50));
        let text = if ix % 100 == 99 { "needle\n" } else { "" };
        write(&path, format!("{filler}{text}").as_bytes());
    }
    let roots = [folder.path().to_path_buf()];
    let matcher = Matcher::new(&Query {
        text: "needle".into(),
        ..Default::default()
    })
    .unwrap();
    let start = Instant::now();
    let mut first = None;
    let totals = matcher.search_files(&roots, &Limits::default(), &AtomicBool::new(false), |_| {
        first.get_or_insert(start.elapsed());
    });
    println!("first {first:?}, all {:?}, {totals:?}", start.elapsed());
    assert_eq!(totals.matches, 100);
    assert!(first.unwrap().as_millis() < 200);
}
