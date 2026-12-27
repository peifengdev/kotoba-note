//! `config.toml`: the few things the user chooses. The user may edit the file
//! by hand, so each value is read on its own, and writing one keeps the rest,
//! comments included.

use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, Item, Value};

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub theme: ThemeChoice,
    /// A locale name. `None` follows the system.
    pub language: Option<String>,
    /// `None` is `notes` in the data folder.
    pub notes_folder: Option<PathBuf>,
    /// `None` is the app's own choice, for the size too.
    pub editor_font: Option<String>,
    pub editor_font_size: Option<f32>,
    /// In the order of the sidebar.
    pub workspaces: Vec<PathBuf>,
}

/// The smallest and the largest size of the text in the editor.
pub const FONT_SIZES: (f32, f32) = (9., 32.);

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
            editor_font: text("editor_font").map(str::to_owned),
            editor_font_size: document
                .get("editor_font_size")
                .and_then(|item| {
                    item.as_float()
                        .or(item.as_integer().map(|size| size as f64))
                })
                .map(|size| (size as f32).clamp(FONT_SIZES.0, FONT_SIZES.1)),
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

pub fn save_theme(path: &Path, theme: ThemeChoice) -> Result<()> {
    change(path, "theme", Some(theme.key().into()))
}

/// `None` follows the system.
pub fn save_language(path: &Path, language: Option<&str>) -> Result<()> {
    change(path, "language", language.map(Value::from))
}

/// `None` is the folder in the data folder.
pub fn save_notes_folder(path: &Path, folder: Option<&Path>) -> Result<()> {
    change(
        path,
        "notes_folder",
        folder.map(|folder| short_path(folder).into()),
    )
}

/// `None` is the app's own font.
pub fn save_editor_font(path: &Path, font: Option<&str>) -> Result<()> {
    change(path, "editor_font", font.map(Value::from))
}

pub fn save_editor_font_size(path: &Path, size: f32) -> Result<()> {
    change(path, "editor_font_size", Some(f64::from(size).into()))
}

/// One on each line.
pub fn save_workspaces(path: &Path, workspaces: &[PathBuf]) -> Result<()> {
    let mut list = Array::new();
    for workspace in workspaces {
        let mut item = Value::from(short_path(workspace));
        item.decor_mut().set_prefix("\n    ");
        list.push_formatted(item);
    }
    if !list.is_empty() {
        list.set_trailing("\n");
        list.set_trailing_comma(true);
    }
    change(path, "workspaces", Some(list.into()))
}

/// Changes one setting and leaves the rest of the file as it is. A file that
/// cannot be parsed is left alone: it may only be missing a quote.
fn change(path: &Path, key: &str, value: Option<Value>) -> Result<()> {
    let mut document = read(path)?;
    match value {
        Some(mut value) => {
            // A comment after the old value stays there.
            if let Some(old) = document.get(key).and_then(Item::as_value) {
                *value.decor_mut() = old.decor().clone();
            }
            document[key] = Item::Value(value);
        }
        None => {
            document.remove(key);
        }
    }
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

/// The path as it is shown and written, with `~` for the home folder.
pub fn short_path(path: &Path) -> String {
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
    fn each_setting_is_written_and_read_again() {
        let (_folder, path) = with_file("editor_font_size = 14 # large\n");
        assert_eq!(Config::load(&path).editor_font_size, Some(14.));
        save_editor_font_size(&path, 15.5).unwrap();
        save_editor_font(&path, Some("Monaco")).unwrap();
        save_language(&path, Some("ja")).unwrap();
        let folder = crate::home_folder().join("Notes");
        save_notes_folder(&path, Some(&folder)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "editor_font_size = 15.5 # large\neditor_font = \"Monaco\"\nlanguage = \"ja\"\nnotes_folder = \"~/Notes\"\n"
        );
        let config = Config::load(&path);
        assert_eq!(config.editor_font.as_deref(), Some("Monaco"));
        assert_eq!(config.notes_folder, Some(folder));

        save_language(&path, None).unwrap();
        save_notes_folder(&path, None).unwrap();
        let config = Config::load(&path);
        assert_eq!((config.language, config.notes_folder), (None, None));

        let (_folder, path) = with_file("editor_font_size = 400\n");
        assert_eq!(Config::load(&path).editor_font_size, Some(FONT_SIZES.1));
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
