//! `session.json`: what was open, so that the next launch looks the same.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::item::Item;
use crate::{Result, save};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub window: Option<Frame>,
    pub sidebar: Sidebar,
    pub tabs: Vec<Tab>,
    /// The index of the tab in front.
    pub active: usize,
    /// The folders shown open in each workspace, as paths from it. The empty
    /// path is the workspace itself.
    pub expanded: BTreeMap<PathBuf, Vec<String>>,
}

/// The window's place on the screen, in points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The screen it was on. The place counts from that screen's corner.
    #[serde(default)]
    pub display: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidebar {
    pub width: f32,
    pub hidden: bool,
}

impl Sidebar {
    pub const MIN_WIDTH: f32 = 200.;
    pub const MAX_WIDTH: f32 = 480.;
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            width: 256.,
            hidden: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    #[serde(flatten)]
    pub item: Item,
    /// A note's title, shown until the note itself is read.
    #[serde(default)]
    pub title: Option<String>,
    /// The selection as byte offsets, and whether the cursor is at its start.
    #[serde(default)]
    pub selection: (usize, usize),
    #[serde(default)]
    pub reversed: bool,
    /// How far the text is scrolled, in points. Zero or less.
    #[serde(default)]
    pub scroll: f64,
    /// The note had no text, so it has no file. Any other tab without a file
    /// is for a note that is gone.
    #[serde(default)]
    pub empty: bool,
}

pub fn path(data_folder: &Path) -> PathBuf {
    data_folder.join("session.json")
}

impl Session {
    /// A session that cannot be read counts as none.
    pub fn load(path: &Path) -> Self {
        let mut session: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        session.active = session.active.min(session.tabs.len().saturating_sub(1));
        session.sidebar.width = session
            .sidebar
            .width
            .clamp(Sidebar::MIN_WIDTH, Sidebar::MAX_WIDTH);
        session
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self).expect("a session is plain data");
        save::write(path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::NoteId;

    fn tab(name: &str) -> Tab {
        Tab {
            item: Item::Note(NoteId::from_name(name).unwrap()),
            title: Some("Plan".into()),
            selection: (3, 9),
            reversed: true,
            scroll: -120.5,
            empty: false,
        }
    }

    #[test]
    fn it_comes_back_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let path = path(folder.path());
        let session = Session {
            window: Some(Frame {
                x: 10.,
                y: 20.,
                width: 900.,
                height: 600.,
                display: Some("built-in".into()),
            }),
            sidebar: Sidebar {
                width: 300.,
                hidden: true,
            },
            tabs: vec![
                tab("20261227-161502"),
                Tab {
                    item: Item::File("/w/メモ.md".into()),
                    title: None,
                    ..tab("20261227-161502-2")
                },
            ],
            active: 1,
            expanded: BTreeMap::from([("/w".into(), vec![String::new(), "src/app".into()])]),
        };
        session.save(&path).unwrap();
        assert_eq!(Session::load(&path), session);
    }

    #[test]
    fn a_missing_or_broken_file_is_an_empty_session() {
        let folder = tempfile::tempdir().unwrap();
        let path = path(folder.path());
        assert_eq!(Session::load(&path), Session::default());
        std::fs::write(&path, "{\"tabs\": [").unwrap();
        assert_eq!(Session::load(&path), Session::default());
    }

    #[test]
    fn values_out_of_range_are_brought_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = path(folder.path());
        let text = r#"{"tabs":[{"note":"20261227-161502"}],"active":7,"sidebar":{"width":9000}}"#;
        std::fs::write(&path, text).unwrap();
        let session = Session::load(&path);
        assert_eq!(session.active, 0);
        assert_eq!(session.sidebar.width, Sidebar::MAX_WIDTH);
        assert_eq!(session.tabs[0].selection, (0, 0));
    }

    /// The name becomes a path, so a session must not be able to point
    /// outside the notes folder.
    #[test]
    fn a_name_that_is_not_a_plain_file_name_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = path(folder.path());
        std::fs::write(&path, r#"{"tabs":[{"note":"../secret"}]}"#).unwrap();
        assert!(Session::load(&path).tabs.is_empty());
    }
}
