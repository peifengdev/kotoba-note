//! The file tree of one workspace: which folders are open and what is in
//! them. It only knows what it is told; reading folders is left to
//! `workspaces`.

use std::collections::{BTreeSet, HashMap};

use kotoba_note_core::files::Entry;

/// Folders are named by their path from the workspace. The workspace itself is
/// the empty path.
#[derive(Default)]
pub struct Tree {
    pub expanded: BTreeSet<String>,
    children: HashMap<String, Vec<Entry>>,
    pub show_ignored: bool,
}

/// One line below the workspace's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line<'a> {
    pub entry: &'a Entry,
    pub depth: usize,
}

impl Tree {
    pub fn new(expanded: Vec<String>) -> Self {
        Self {
            expanded: expanded.into_iter().collect(),
            ..Self::default()
        }
    }

    /// The open folders laid flat, from top to bottom.
    pub fn lines(&self) -> Vec<Line<'_>> {
        fn walk<'a>(tree: &'a Tree, folder: &str, depth: usize, lines: &mut Vec<Line<'a>>) {
            for entry in tree.children.get(folder).into_iter().flatten() {
                lines.push(Line { entry, depth });
                if entry.is_dir && tree.expanded.contains(&entry.relative) {
                    walk(tree, &entry.relative, depth + 1, lines);
                }
            }
        }
        let mut lines = Vec::new();
        if self.expanded.contains("") {
            walk(self, "", 0, &mut lines);
        }
        lines
    }

    pub fn is_read(&self, folder: &str) -> bool {
        self.children.contains_key(folder)
    }

    /// The folders whose contents are known.
    pub fn read_folders(&self) -> impl Iterator<Item = &String> {
        self.children.keys()
    }

    /// Takes in what is in a folder. Returns the folders in it that are open
    /// and have not been read.
    pub fn fill(&mut self, folder: String, entries: Vec<Entry>) -> Vec<String> {
        let unread = entries
            .iter()
            .filter(|entry| {
                entry.is_dir
                    && self.expanded.contains(&entry.relative)
                    && !self.is_read(&entry.relative)
            })
            .map(|entry| entry.relative.clone())
            .collect();
        self.children.insert(folder, entries);
        unread
    }

    /// The folder is gone, with everything below it.
    pub fn remove(&mut self, folder: &str) {
        self.expanded.retain(|open| !is_in(open, folder));
        self.forget(folder);
    }

    /// Closes a folder. The folders in it stay open for the next time, but
    /// nothing in them is followed until then.
    pub fn collapse(&mut self, folder: &str) {
        self.expanded.remove(folder);
        self.forget(folder);
    }

    /// Nothing can be read any more, but it may come back.
    pub fn forget_all(&mut self) {
        self.children.clear();
    }

    fn forget(&mut self, folder: &str) {
        self.children.retain(|read, _| !is_in(read, folder));
    }

    /// Opens every folder above this path.
    pub fn open_to(&mut self, relative: &str) {
        self.expanded.insert(String::new());
        for (at, _) in relative.match_indices('/') {
            self.expanded.insert(relative[..at].to_owned());
        }
    }

    /// A folder has another name now.
    pub fn renamed(&mut self, from: &str, to: &str) {
        self.expanded = std::mem::take(&mut self.expanded)
            .into_iter()
            .map(|open| match is_in(&open, from) {
                true => format!("{to}{}", &open[from.len()..]),
                false => open,
            })
            .collect();
        self.forget(from);
    }
}

/// The folder something is in.
pub fn parent(relative: &str) -> &str {
    relative.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// Whether a path is this folder or something below it.
fn is_in(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(relative: &str, is_dir: bool) -> Entry {
        Entry {
            name: relative.rsplit('/').next().unwrap().to_owned(),
            relative: relative.to_owned(),
            is_dir,
            ignored: false,
        }
    }

    fn tree() -> Tree {
        let mut tree = Tree::default();
        tree.fill("".into(), vec![entry("src", true), entry("a.rs", false)]);
        tree.fill(
            "src".into(),
            vec![entry("src/app", true), entry("src/main.rs", false)],
        );
        tree.fill("src/app".into(), vec![entry("src/app/view.rs", false)]);
        tree
    }

    fn shown(tree: &Tree) -> Vec<(&str, usize)> {
        let lines = tree.lines().into_iter();
        lines
            .map(|line| (line.entry.relative.as_str(), line.depth))
            .collect()
    }

    #[test]
    fn only_open_folders_show_what_is_in_them() {
        let mut tree = tree();
        assert!(shown(&tree).is_empty());
        tree.expanded.insert("".into());
        assert_eq!(shown(&tree), [("src", 0), ("a.rs", 0)]);
        tree.open_to("src/app/view.rs");
        assert_eq!(
            shown(&tree),
            [
                ("src", 0),
                ("src/app", 1),
                ("src/app/view.rs", 2),
                ("src/main.rs", 1),
                ("a.rs", 0)
            ]
        );
    }

    #[test]
    fn a_closed_folder_opens_again_as_it_was() {
        let mut tree = tree();
        tree.open_to("src/app/view.rs");
        tree.collapse("src");
        assert_eq!(shown(&tree), [("src", 0), ("a.rs", 0)]);
        assert!(!tree.is_read("src/app"));
        tree.expanded.insert("src".into());
        let unread = tree.fill("src".into(), vec![entry("src/app", true)]);
        assert_eq!(unread, ["src/app"]);
    }

    #[test]
    fn a_renamed_folder_stays_open_and_a_deleted_one_does_not() {
        let mut tree = tree();
        tree.open_to("src/app/view.rs");
        tree.expanded.insert("src2".into());
        tree.renamed("src", "lib");
        assert_eq!(
            tree.expanded.iter().collect::<Vec<_>>(),
            ["", "lib", "lib/app", "src2"]
        );
        tree.remove("lib");
        assert_eq!(tree.expanded.iter().collect::<Vec<_>>(), ["", "src2"]);
    }

    #[test]
    fn the_folder_above() {
        assert_eq!(parent("src/app/view.rs"), "src/app");
        assert_eq!(parent("a.rs"), "");
    }
}
