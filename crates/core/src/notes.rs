//! The notes folder: one Markdown file for each note, named by the time the
//! note was made.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};

use jiff::civil::Date;
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::relocate::Moves;
use crate::{Error, Result, save, trash};

const EXTENSION: &str = "md";
/// The longest title, in characters as the reader sees them.
const TITLE_LENGTH: usize = 60;

/// A note's file name without the extension. It never changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NoteId(String);

impl NoteId {
    /// `None` for anything that is not a plain, visible file name.
    pub fn from_name(name: &str) -> Option<Self> {
        let plain = !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\0']);
        plain.then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for NoteId {
    type Error = String;

    fn try_from(name: String) -> std::result::Result<Self, String> {
        Self::from_name(&name).ok_or_else(|| format!("not a note's name: {name:?}"))
    }
}

impl From<NoteId> for String {
    fn from(id: NoteId) -> Self {
        id.0
    }
}

/// What the Notes list shows of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub id: NoteId,
    /// `None` when the note has no text to take a title from.
    pub title: Option<String>,
    pub length: Length,
    pub edited: Timestamp,
}

impl Summary {
    fn new(id: NoteId, text: &str, edited: Timestamp) -> Self {
        Self {
            id,
            title: title(text.lines()),
            length: Length::of(text),
            edited,
        }
    }
}

/// The notes in one folder.
///
/// Safe to share between threads. Writing is left to one of them, see
/// [`crate::autosave`].
pub struct Notes {
    /// Locked for as long as a file in it is used, so that the notes do not
    /// move meanwhile.
    folder: RwLock<PathBuf>,
    /// The notes this process has given a name, read or written, each with the
    /// hash of the text its file had then. `None` while there is no file.
    known: Mutex<HashMap<NoteId, Option<u64>>>,
}

impl Notes {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder: RwLock::new(folder),
            known: Mutex::default(),
        }
    }

    fn folder(&self) -> RwLockReadGuard<'_, PathBuf> {
        self.folder.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn path(&self, id: &NoteId) -> PathBuf {
        path_in(&self.folder(), id)
    }

    /// The note a file is, if it is one. The path has no links in it.
    pub fn id_of(&self, path: &Path) -> Option<NoteId> {
        let folder = self.folder().canonicalize().ok()?;
        let is_note = path.parent()? == folder && path.extension()? == EXTENSION;
        is_note.then(|| NoteId::from_name(path.file_stem()?.to_str()?))?
    }

    /// A name for a new note. The file is made when there is text to write.
    pub fn new_id(&self, now: &ZonedDateTime) -> NoteId {
        self.free_id(&self.folder(), now.strftime("%Y%m%d-%H%M%S").to_string())
    }

    /// This name, or the first one with a number that no note has.
    fn free_id(&self, folder: &Path, base: String) -> NoteId {
        let mut known = self.known();
        let mut id = NoteId(base.clone());
        let mut count = 1;
        while known.contains_key(&id) || path_in(folder, &id).symlink_metadata().is_ok() {
            count += 1;
            id = NoteId(format!("{base}-{count}"));
        }
        known.insert(id.clone(), None);
        id
    }

    /// Every note, the last edited first. A note whose text cannot be read is
    /// listed too, under its file name.
    pub fn list(&self) -> Result<Vec<Summary>> {
        let folder = self.folder();
        let mut notes: Vec<Summary> = ids_in(&folder)?
            .into_iter()
            .map(|id| {
                let path = path_in(&folder, &id);
                let edited = edited(&path).unwrap_or_default();
                match read_text(&path) {
                    Ok(text) => Summary::new(id, &text, edited),
                    Err(_) => Summary {
                        title: Some(id.0.clone()),
                        id,
                        length: Length::default(),
                        edited,
                    },
                }
            })
            .collect();
        notes.sort_by(|a, b| b.edited.cmp(&a.edited).then_with(|| b.id.0.cmp(&a.id.0)));
        Ok(notes)
    }

    pub fn read(&self, id: &NoteId) -> Result<String> {
        let text = read_text(&path_in(&self.folder(), id))?;
        self.known().insert(id.clone(), Some(hash(text.as_bytes())));
        Ok(text)
    }

    /// Writes the note. `None` when it has no text and no file: an empty note
    /// does not get one.
    ///
    /// If something else changed the file since this process last read or
    /// wrote it, a synced folder for example, that text is first kept as a
    /// note of its own.
    pub fn write(&self, id: &NoteId, text: &str, now: &ZonedDateTime) -> Result<Option<Summary>> {
        let folder = self.folder();
        let path = path_in(&folder, id);
        match std::fs::read(&path) {
            Ok(there) if there == text.as_bytes() => {}
            Ok(there) => {
                let expected = self.known().get(id).copied().flatten();
                if expected != Some(hash(&there)) {
                    let other = self.free_id(&folder, now.strftime("%Y%m%d-%H%M%S").to_string());
                    save::write(&path_in(&folder, &other), &there)?;
                }
                save::write(&path, text)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if is_empty(text) {
                    return Ok(None);
                }
                save::write(&path, text)?;
            }
            Err(error) => return Err(Error::io(path)(error)),
        }
        self.known().insert(id.clone(), Some(hash(text.as_bytes())));
        let edited = edited(&path).unwrap_or_else(|| now.timestamp());
        Ok(Some(Summary::new(id.clone(), text, edited)))
    }

    /// Goes on in another folder. With `bring`, the notes move there; without,
    /// they stay where they are. `keep` writes the choice down. When any of it
    /// fails, everything is as it was.
    ///
    /// Notes keep their names. If another note has the name there, that one
    /// gets a new one.
    pub fn change_folder(
        &self,
        to: PathBuf,
        bring: bool,
        keep: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut folder = self.folder.write().unwrap_or_else(PoisonError::into_inner);
        std::fs::create_dir_all(&to).map_err(Error::io(&to))?;
        let is_same = match (std::fs::canonicalize(&*folder), std::fs::canonicalize(&to)) {
            (Ok(from), Ok(to)) => from == to,
            _ => false,
        };
        let mut moves = Moves::default();
        let mut bring_all = || {
            for id in ids_in(&folder)? {
                let spare = || path_in(&to, &self.free_id(&to, id.0.clone()));
                moves.bring(&path_in(&folder, &id), &path_in(&to, &id), spare)?;
            }
            Ok(())
        };
        let moved = match bring && !is_same {
            true => bring_all(),
            false => Ok(()),
        };
        if let Err(error) = moved.and_then(|()| keep()) {
            moves.undo();
            return Err(error);
        }
        moves.finish();
        *folder = to;
        Ok(())
    }

    /// Moves the note's file to the Trash and returns where it is now. A note
    /// that never had text has no file to move.
    pub fn trash(&self, id: &NoteId) -> Result<Option<PathBuf>> {
        let folder = self.folder();
        let path = path_in(&folder, id);
        if path.symlink_metadata().is_err() {
            return Ok(None);
        }
        trash::move_to_trash(&path).map(Some)
    }

    /// Removes the note's file if there is no text in it. Says whether the
    /// note is gone.
    pub fn discard_if_empty(&self, id: &NoteId) -> Result<bool> {
        let folder = self.folder();
        let path = path_in(&folder, id);
        match read_text(&path) {
            Ok(text) if is_empty(&text) => std::fs::remove_file(&path)
                .map(|()| true)
                .map_err(Error::io(path)),
            Ok(_) => Ok(false),
            Err(error) if error.is_not_found() => Ok(true),
            Err(error) => Err(error),
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<NoteId, Option<u64>>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn path_in(folder: &Path, id: &NoteId) -> PathBuf {
    folder.join(format!("{}.{EXTENSION}", id.0))
}

/// The notes in a folder, in no order. A folder that is not there has none.
fn ids_in(folder: &Path) -> Result<Vec<NoteId>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(Error::io(folder)(error)),
    };
    let ids = entries.filter_map(|entry| {
        let path = entry.ok()?.path();
        let is_note = path.extension()? == EXTENSION && path.is_file();
        is_note.then(|| NoteId::from_name(path.file_stem()?.to_str()?))?
    });
    Ok(ids.collect())
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(Error::io(path))?;
    String::from_utf8(bytes).map_err(|_| Error::NotText {
        path: path.to_path_buf(),
    })
}

/// When a file was last written. `None` when it is not there.
pub fn edited(path: &Path) -> Option<Timestamp> {
    let time = std::fs::metadata(path).ok()?.modified().ok()?;
    Timestamp::try_from(time).ok()
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Whether a note with this text counts as empty.
pub fn is_empty(text: &str) -> bool {
    text.trim().is_empty()
}

/// A note's title: its first line with text in it, without heading marks.
/// Takes lines, so that a long text need not be put together for it.
pub fn title(lines: impl IntoIterator<Item = impl AsRef<str>>) -> Option<String> {
    lines.into_iter().find_map(|line| {
        let line = line.as_ref().trim();
        let unmarked = line.trim_start_matches('#');
        let marks = line.len() - unmarked.len();
        let heading =
            (1..=6).contains(&marks) && (unmarked.is_empty() || unmarked.starts_with([' ', '\t']));
        let text = if heading { unmarked.trim_start() } else { line };
        (!text.is_empty()).then(|| text.graphemes(true).take(TITLE_LENGTH).collect())
    })
}

/// How long a text is. English counts words, Japanese and Chinese count
/// characters, so the interface needs both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Length {
    pub words: usize,
    /// Without spaces and line breaks.
    pub characters: usize,
}

impl Length {
    pub fn of(text: &str) -> Self {
        Self {
            words: text.unicode_words().count(),
            characters: text.chars().filter(|c| !c.is_whitespace()).count(),
        }
    }
}

/// How long ago something was, in the steps the interface shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    JustNow,
    Minutes(i64),
    Hours(i64),
    Yesterday,
    /// Earlier this year.
    Date(Date),
    /// In another year.
    DateWithYear(Date),
}

impl Age {
    pub fn of(time: Timestamp, now: &ZonedDateTime) -> Self {
        let then = time.to_zoned_datetime(now.time_zone().clone());
        let seconds = now.timestamp().as_second() - time.as_second();
        let days_apart = now
            .date()
            .since(then.date())
            .map(|span| span.get_days())
            .unwrap_or(0);
        match (days_apart, seconds) {
            (_, ..60) => Self::JustNow,
            (_, ..3600) => Self::Minutes(seconds / 60),
            (0, _) => Self::Hours(seconds / 3600),
            (1, _) => Self::Yesterday,
            _ if then.year() == now.year() => Self::Date(then.date()),
            _ => Self::DateWithYear(then.date()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Notes) {
        let folder = tempfile::tempdir().unwrap();
        let notes = Notes::new(folder.path().join("notes"));
        (folder, notes)
    }

    fn at(time: &str) -> ZonedDateTime {
        format!("{time}[Asia/Tokyo]").parse().unwrap()
    }

    fn noon() -> ZonedDateTime {
        at("2026-12-27T12:00:00")
    }

    fn titled(text: &str) -> Option<String> {
        title(text.lines())
    }

    fn files(notes: &Notes) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&*notes.folder())
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn the_title_is_the_first_line_with_text() {
        assert_eq!(titled("\n  \n## Plan\nmore").as_deref(), Some("Plan"));
        assert_eq!(titled("  plain  ").as_deref(), Some("plain"));
        assert_eq!(titled("#\n\nnext").as_deref(), Some("next"));
        assert_eq!(titled("#tag first").as_deref(), Some("#tag first"));
        assert_eq!(titled("####### seven").as_deref(), Some("####### seven"));
        assert_eq!(titled(" \n\n"), None);
    }

    #[test]
    fn a_long_title_is_cut_between_characters() {
        let family = "👨‍👩‍👧";
        let title = titled(&family.repeat(100)).unwrap();
        assert_eq!(title, family.repeat(TITLE_LENGTH));
    }

    #[test]
    fn length_is_in_words_and_in_characters() {
        let length = |words, characters| Length { words, characters };
        assert_eq!(Length::of("Ship date: **Jan 9**."), length(4, 18));
        assert_eq!(Length::of("新增 筆記\n"), length(4, 4));
        assert_eq!(Length::of("  \n"), length(0, 0));
    }

    #[test]
    fn a_name_is_the_time_and_never_used_twice() {
        let (_folder, notes) = store();
        let now = at("2026-12-27T16:15:02");
        assert_eq!(notes.new_id(&now).as_str(), "20261227-161502");
        assert_eq!(notes.new_id(&now).as_str(), "20261227-161502-2");
        // A file from another run counts as well.
        std::fs::create_dir_all(&*notes.folder()).unwrap();
        std::fs::write(notes.folder().join("20261227-161502-3.md"), "x").unwrap();
        assert_eq!(notes.new_id(&now).as_str(), "20261227-161502-4");
    }

    #[test]
    fn what_is_written_can_be_read_and_listed() {
        let (_folder, notes) = store();
        let id = notes.new_id(&noon());
        let summary = notes
            .write(&id, "# Plan\n\ntwo words", &noon())
            .unwrap()
            .unwrap();
        assert_eq!(summary.title.as_deref(), Some("Plan"));
        assert_eq!(summary.length.words, 3);
        assert_eq!(notes.read(&id).unwrap(), "# Plan\n\ntwo words");
        assert_eq!(notes.list().unwrap(), [summary]);
    }

    #[test]
    fn the_list_starts_with_the_last_edited() {
        let (_folder, notes) = store();
        let ids: Vec<NoteId> = (0..3).map(|_| notes.new_id(&noon())).collect();
        for (id, day) in ids.iter().zip([10, 30, 20]) {
            notes.write(id, "text", &noon()).unwrap();
            let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(day * 86_400);
            let file = std::fs::File::options()
                .write(true)
                .open(notes.path(id))
                .unwrap();
            file.set_modified(time).unwrap();
        }
        let listed: Vec<NoteId> = notes.list().unwrap().into_iter().map(|n| n.id).collect();
        assert_eq!(listed, [ids[1].clone(), ids[2].clone(), ids[0].clone()]);
    }

    #[test]
    fn the_list_skips_what_is_not_a_note_but_not_a_damaged_one() {
        let (_folder, notes) = store();
        assert_eq!(notes.list().unwrap(), []);
        std::fs::create_dir_all(notes.folder().join("folder.md")).unwrap();
        std::fs::write(notes.folder().join(".hidden.md"), "x").unwrap();
        std::fs::write(notes.folder().join("picture.png"), "x").unwrap();
        std::fs::write(notes.folder().join("damaged.md"), [0xFF, 0xFE, 0x00]).unwrap();
        let listed = notes.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title.as_deref(), Some("damaged"));
        assert!(matches!(
            notes.read(&listed[0].id),
            Err(Error::NotText { .. })
        ));
    }

    #[test]
    fn an_empty_note_never_gets_a_file() {
        let (_folder, notes) = store();
        let id = notes.new_id(&noon());
        assert_eq!(notes.write(&id, " \n", &noon()).unwrap(), None);
        assert!(notes.discard_if_empty(&id).unwrap());
        assert!(files(&notes).is_empty());
    }

    #[test]
    fn a_note_that_was_emptied_is_discarded_and_others_are_not() {
        let (_folder, notes) = store();
        let (emptied, kept) = (notes.new_id(&noon()), notes.new_id(&noon()));
        notes.write(&emptied, "text", &noon()).unwrap();
        notes.write(&emptied, "", &noon()).unwrap();
        notes.write(&kept, "text", &noon()).unwrap();
        assert!(notes.discard_if_empty(&emptied).unwrap());
        assert!(!notes.discard_if_empty(&kept).unwrap());
        assert_eq!(files(&notes), ["20261227-120000-2.md"]);
    }

    #[test]
    fn text_changed_by_something_else_is_kept_as_another_note() {
        let (_folder, notes) = store();
        let id = notes.new_id(&noon());
        notes.write(&id, "mine", &noon()).unwrap();
        std::fs::write(notes.path(&id), "from the other Mac").unwrap();
        notes.write(&id, "mine, longer", &noon()).unwrap();
        assert_eq!(notes.read(&id).unwrap(), "mine, longer");
        assert_eq!(files(&notes).len(), 2);
        let copy = NoteId::from_name("20261227-120000-2").unwrap();
        assert_eq!(notes.read(&copy).unwrap(), "from the other Mac");
        // Its own writes do not count as someone else's.
        notes.write(&id, "mine, longer still", &noon()).unwrap();
        assert_eq!(files(&notes).len(), 2);
    }

    #[test]
    fn a_deleted_note_is_in_the_trash() {
        let (_folder, notes) = store();
        let id = notes.new_id(&noon());
        assert_eq!(notes.trash(&id).unwrap(), None);
        notes.write(&id, "text", &noon()).unwrap();
        let trashed = notes.trash(&id).unwrap().unwrap();
        assert!(files(&notes).is_empty());
        assert_eq!(std::fs::read_to_string(&trashed).unwrap(), "text");
        std::fs::remove_file(trashed).unwrap();
    }

    #[test]
    fn age_goes_from_minutes_to_dates() {
        let now = at("2026-12-27T12:00:00");
        let age = |time: &str| Age::of(at(time).timestamp(), &now);
        assert_eq!(age("2026-12-27T11:59:30"), Age::JustNow);
        // A clock that was ahead.
        assert_eq!(age("2026-12-27T12:05:00"), Age::JustNow);
        assert_eq!(age("2026-12-27T11:48:00"), Age::Minutes(12));
        assert_eq!(age("2026-12-27T01:00:00"), Age::Hours(11));
        assert_eq!(age("2026-12-26T23:00:00"), Age::Yesterday);
        assert_eq!(
            age("2026-12-21T09:00:00"),
            Age::Date(jiff::civil::date(2026, 12, 21))
        );
        assert_eq!(
            age("2025-12-31T09:00:00"),
            Age::DateWithYear(jiff::civil::date(2025, 12, 31))
        );
        let midnight = at("2026-12-27T00:10:00");
        assert_eq!(
            Age::of(at("2026-12-26T23:50:00").timestamp(), &midnight),
            Age::Minutes(20)
        );
    }
}
