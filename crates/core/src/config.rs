//! `config.toml`: the few things the user chooses. The user may edit the file
//! by hand, so each value is read on its own, and writing one keeps the rest,
//! comments included.

use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, value};

use crate::{Error, Result, save};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    /// Light or dark, following the system.
    #[default]
    Auto,
    Light,
    Dark,
    Kotoba,
}

impl ThemeChoice {
    /// In the order ⌥⌘T goes through them.
    pub const ALL: [Self; 4] = [Self::Auto, Self::Light, Self::Dark, Self::Kotoba];

    /// The name in the config file.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Kotoba => "kotoba",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.key() == key)
    }

    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|theme| *theme == self);
        Self::ALL[(at.unwrap_or(0) + 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub theme: ThemeChoice,
    /// A locale name. `None` follows the system.
    pub language: Option<String>,
    /// `None` is `notes` in the data folder.
    pub notes_folder: Option<PathBuf>,
    /// In the order of the sidebar.
    pub workspaces: Vec<PathBuf>,
}

pub fn path(data_folder: &Path) -> PathBuf {
    data_folder.join("config.toml")
}

impl Config {
    /// A file, or a value in it, that cannot be read counts as not set.
    pub fn load(path: &Path) -> Self {
        let document = read(path).unwrap_or_default();
        let text = |key: &str| document.get(key).and_then(|item| item.as_str());
        Self {
            theme: text("theme")
                .and_then(ThemeChoice::from_key)
                .unwrap_or_default(),
            language: text("language").map(str::to_owned),
            notes_folder: text("notes_folder").map(expand_home),
            workspaces: document
                .get("workspaces")
                .and_then(|item| item.as_array())
                .into_iter()
                .flatten()
                .filter_map(|item| item.as_str().map(expand_home))
                .collect(),
        }
    }

    pub fn notes_folder(&self, data_folder: &Path) -> PathBuf {
        self.notes_folder
            .clone()
            .unwrap_or_else(|| data_folder.join("notes"))
    }
}

/// Changes the theme in the file. A file that cannot be parsed is left alone:
/// it may only be missing a quote.
pub fn save_theme(path: &Path, theme: ThemeChoice) -> Result<()> {
    let mut document = read(path)?;
    document["theme"] = value(theme.key());
    save::write(path, document.to_string())
}

/// Changes the list of workspaces in the file, one on each line.
pub fn save_workspaces(path: &Path, workspaces: &[PathBuf]) -> Result<()> {
    let mut document = read(path)?;
    let mut list = Array::new();
    for workspace in workspaces {
        let mut item = toml_edit::Value::from(shorten_home(workspace));
        item.decor_mut().set_prefix("\n    ");
        list.push_formatted(item);
    }
    if !list.is_empty() {
        list.set_trailing("\n");
        list.set_trailing_comma(true);
    }
    document["workspaces"] = value(list);
    save::write(path, document.to_string())
}

fn read(path: &Path) -> Result<DocumentMut> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Error::io(path)(error)),
    };
    text.parse()
        .map_err(|error: toml_edit::TomlError| Error::Config {
            path: path.to_path_buf(),
            message: error.to_string(),
        })
}

fn expand_home(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => crate::home_folder().join(rest),
        None => PathBuf::from(path),
    }
}

fn shorten_home(path: &Path) -> String {
    match path.strip_prefix(crate::home_folder()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = path(folder.path());
        std::fs::write(&path, text).unwrap();
        (folder, path)
    }

    #[test]
    fn no_file_means_the_defaults() {
        let folder = tempfile::tempdir().unwrap();
        let config = Config::load(&path(folder.path()));
        assert_eq!(config, Config::default());
        assert_eq!(
            config.notes_folder(folder.path()),
            folder.path().join("notes")
        );
    }

    #[test]
    fn a_wrong_value_does_not_hide_the_others() {
        let (_folder, path) = with_file("theme = 3\nlanguage = \"ja\"\nnotes_folder = \"/n\"\n");
        let config = Config::load(&path);
        assert_eq!(config.theme, ThemeChoice::Auto);
        assert_eq!(config.language.as_deref(), Some("ja"));
        assert_eq!(config.notes_folder, Some(PathBuf::from("/n")));
    }

    #[test]
    fn home_can_be_written_as_a_tilde() {
        let (_folder, path) = with_file("notes_folder = \"~/Notes\"\n");
        let folder = Config::load(&path).notes_folder.unwrap();
        assert_eq!(folder, crate::home_folder().join("Notes"));
    }

    #[test]
    fn saving_the_theme_keeps_the_rest_of_the_file() {
        let (_folder, path) = with_file("# mine\nlanguage = \"ja\" # for now\ntheme = \"dark\"\n");
        save_theme(&path, ThemeChoice::Kotoba).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# mine\nlanguage = \"ja\" # for now\ntheme = \"kotoba\"\n"
        );
    }

    #[test]
    fn workspaces_keep_their_order_and_the_rest_of_the_file() {
        let (_folder, path) = with_file("# mine\ntheme = \"dark\"\nworkspaces = [\"/old\"]\n");
        let workspaces = [
            crate::home_folder().join("Projects/web"),
            "/Volumes/Disk/メモ".into(),
        ];
        save_workspaces(&path, &workspaces).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# mine\ntheme = \"dark\"\nworkspaces = [\n    \"~/Projects/web\",\n    \"/Volumes/Disk/メモ\",\n]\n"
        );
        assert_eq!(Config::load(&path).workspaces, workspaces);
        save_workspaces(&path, &[]).unwrap();
        assert!(Config::load(&path).workspaces.is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_parsed_is_not_written() {
        let broken = "language = \"ja\nnotes_folder = \"/n\"\n";
        let (_folder, path) = with_file(broken);
        assert!(save_theme(&path, ThemeChoice::Dark).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    }

    #[test]
    fn the_themes_go_round() {
        let mut theme = ThemeChoice::Auto;
        for expected in ["light", "dark", "kotoba", "auto"] {
            theme = theme.next();
            assert_eq!(theme.key(), expected);
        }
    }
}
