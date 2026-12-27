//! Writes notes, unsaved edits to files and the session while the user works.
//!
//! One thread does all the writing, so writes to a file never overtake each
//! other and the interface never waits for the disk.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use jiff::ZonedDateTime;

use crate::cache::{Cache, Edit};
use crate::files::TextFile;
use crate::item::{Item, moved};
use crate::notes::{NoteId, Notes, Summary};
use crate::session::Session;
use crate::{Error, Result};

/// After the last keystroke.
const PAUSE: Duration = Duration::from_millis(400);
/// During continuous typing, and before trying again after a failed write.
const LONGEST_WAIT: Duration = Duration::from_secs(2);

/// What the thread did. Reported from that thread.
#[derive(Debug)]
pub enum Event {
    Listed(Result<Vec<Summary>>),
    Saved(Summary),
    /// The unsaved edits to a file are in the cache.
    Kept(PathBuf),
    /// The text stays in memory and is tried again.
    SaveFailed(Item, Error),
    /// Deleted by the user, or empty when its tab closed.
    Removed(NoteId),
    DeleteFailed(NoteId, Error),
    /// The notes are in the folder asked for, or all is as it was.
    FolderChanged(Result<()>),
}

/// Gives the text when it is time to write. An editor can hand over a cheap
/// copy of its own structure on every keystroke this way.
type Text = Box<dyn FnOnce() -> String + Send>;

/// A text to write, and what it takes to write it.
enum Pending {
    Note(Text),
    File { base: Arc<TextFile>, text: Text },
}

enum Message {
    List,
    Edit(Item, Pending),
    ForgetFile(PathBuf),
    Renamed(PathBuf, PathBuf),
    Session(Session),
    Closed(NoteId),
    Delete(NoteId),
    ChangeFolder {
        to: PathBuf,
        bring: bool,
        keep: Box<dyn FnOnce() -> Result<()> + Send>,
    },
    /// Write everything now. The sender gets what could not be written.
    Flush(Option<Sender<Vec<(Item, Error)>>>),
}

/// The handle to the thread. Dropping it writes what is left.
pub struct Autosave {
    messages: Option<Sender<Message>>,
    thread: Option<JoinHandle<()>>,
}

impl Autosave {
    pub fn start(
        notes: Arc<Notes>,
        cache: Arc<Cache>,
        session_path: PathBuf,
        report: impl Fn(Event) + Send + 'static,
    ) -> Self {
        let (sender, receiver) = channel();
        let worker = Worker {
            notes,
            cache,
            session_path,
            report: Box::new(report),
            edits: HashMap::new(),
            session: None,
        };
        let thread = std::thread::Builder::new()
            .name("autosave".into())
            .spawn(move || worker.run(receiver))
            .expect("the system can start a thread");
        Self {
            messages: Some(sender),
            thread: Some(thread),
        }
    }

    /// Asks for [`Event::Listed`].
    pub fn list(&self) {
        self.send(Message::List);
    }

    /// The note's text changed. Only the latest text is written.
    pub fn edit(&self, id: NoteId, text: impl FnOnce() -> String + Send + 'static) {
        self.send(Message::Edit(Item::Note(id), Pending::Note(Box::new(text))));
    }

    /// The text of a file changed in the editor. It goes into the cache, not
    /// into the file. `base` is the file as it was read.
    pub fn edit_file(
        &self,
        path: PathBuf,
        base: Arc<TextFile>,
        text: impl FnOnce() -> String + Send + 'static,
    ) {
        let text = Box::new(text);
        self.send(Message::Edit(
            Item::File(path),
            Pending::File { base, text },
        ));
    }

    /// The edits to a file were saved, undone or thrown away.
    pub fn forget_file(&self, path: PathBuf) {
        self.send(Message::ForgetFile(path));
    }

    /// A file, or a folder with files in it, was renamed.
    pub fn renamed(&self, from: PathBuf, to: PathBuf) {
        self.send(Message::Renamed(from, to));
    }

    /// Tabs, cursors, scrolling or the window changed.
    pub fn session(&self, session: Session) {
        self.send(Message::Session(session));
    }

    /// The note's tab closed: the note goes if there is nothing in it.
    pub fn closed(&self, id: NoteId) {
        self.send(Message::Closed(id));
    }

    /// Moves the note to the Trash, with its latest text.
    pub fn delete(&self, id: NoteId) {
        self.send(Message::Delete(id));
    }

    /// Goes on in another folder, once everything is written. See
    /// [`Notes::change_folder`]. Asks for [`Event::FolderChanged`], and for
    /// the new list.
    pub fn change_folder(
        &self,
        to: PathBuf,
        bring: bool,
        keep: impl FnOnce() -> Result<()> + Send + 'static,
    ) {
        let keep = Box::new(keep);
        self.send(Message::ChangeFolder { to, bring, keep });
    }

    /// Writes everything now, without waiting for it.
    pub fn flush_soon(&self) {
        self.send(Message::Flush(None));
    }

    /// Writes everything and waits for it. Returns what could not be written.
    pub fn flush(&self) -> Vec<(Item, Error)> {
        let (sender, receiver) = channel();
        self.send(Message::Flush(Some(sender)));
        receiver.recv().unwrap_or_default()
    }

    fn send(&self, message: Message) {
        if let Some(messages) = &self.messages {
            let _ = messages.send(message);
        }
    }
}

impl Drop for Autosave {
    fn drop(&mut self) {
        // Closing the channel is what ends the thread.
        self.messages = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// When something that keeps changing is to be written.
#[derive(Clone, Copy)]
struct Due {
    since: Instant,
    at: Instant,
}

impl Due {
    fn changed(earlier: Option<Due>, now: Instant) -> Self {
        let since = earlier.map_or(now, |due| due.since);
        Self {
            since,
            at: (now + PAUSE).min(since + LONGEST_WAIT),
        }
    }

    fn retry(now: Instant) -> Self {
        Self {
            since: now,
            at: now + LONGEST_WAIT,
        }
    }
}

struct Worker {
    notes: Arc<Notes>,
    cache: Arc<Cache>,
    session_path: PathBuf,
    report: Box<dyn Fn(Event) + Send>,
    edits: HashMap<Item, (Due, Pending)>,
    session: Option<(Due, Session)>,
}

impl Worker {
    fn run(mut self, messages: Receiver<Message>) {
        loop {
            let message = match self.next_due() {
                Some(due) => messages.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(message) => self.handle(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.write_all();
                    return;
                }
            }
            self.write_due(Instant::now());
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::List => (self.report)(Event::Listed(self.notes.list())),
            Message::Edit(item, pending) => {
                let earlier = self.edits.get(&item).map(|(due, _)| *due);
                let due = Due::changed(earlier, Instant::now());
                self.edits.insert(item, (due, pending));
            }
            // An entry that stays by accident does no harm: when the file is
            // opened, its edits turn out to be on disk.
            Message::ForgetFile(path) => {
                let _ = self.cache.forget(&path);
                self.edits.remove(&Item::File(path));
            }
            Message::Renamed(from, to) => {
                let waiting: Vec<(Item, PathBuf)> = self
                    .edits
                    .keys()
                    .filter_map(|item| Some((item.clone(), moved(item.file()?, &from, &to)?)))
                    .collect();
                for (item, path) in waiting {
                    if let Some(edit) = self.edits.remove(&item) {
                        self.edits.insert(Item::File(path), edit);
                    }
                }
                let _ = self.cache.rename(&from, &to);
            }
            Message::Session(session) => {
                let earlier = self.session.as_ref().map(|(due, _)| *due);
                self.session = Some((Due::changed(earlier, Instant::now()), session));
            }
            Message::Closed(id) => {
                if self.write_item(&Item::Note(id.clone())).is_none()
                    && let Ok(true) = self.notes.discard_if_empty(&id)
                {
                    (self.report)(Event::Removed(id));
                }
            }
            Message::Delete(id) => {
                let failure = self
                    .write_item(&Item::Note(id.clone()))
                    .or_else(|| self.notes.trash(&id).err());
                (self.report)(match failure {
                    None => Event::Removed(id),
                    Some(error) => Event::DeleteFailed(id, error),
                });
            }
            Message::ChangeFolder { to, bring, keep } => {
                let changed = match self.write_all().pop() {
                    None => self.notes.change_folder(to, bring, keep),
                    Some((_, error)) => Err(error),
                };
                (self.report)(Event::FolderChanged(changed));
                (self.report)(Event::Listed(self.notes.list()));
            }
            Message::Flush(reply) => {
                let failures = self.write_all();
                if let Some(reply) = reply {
                    let _ = reply.send(failures);
                }
            }
        }
    }

    fn next_due(&self) -> Option<Instant> {
        let edits = self.edits.values().map(|(due, _)| due.at);
        edits
            .chain(self.session.iter().map(|(due, _)| due.at))
            .min()
    }

    fn write_due(&mut self, now: Instant) {
        let due: Vec<Item> = self
            .edits
            .iter()
            .filter(|(_, (due, _))| due.at <= now)
            .map(|(item, _)| item.clone())
            .collect();
        for item in due {
            if let Some(error) = self.write_item(&item) {
                (self.report)(Event::SaveFailed(item, error));
            }
        }
        if self.session.as_ref().is_some_and(|(due, _)| due.at <= now) {
            self.write_session();
        }
    }

    fn write_all(&mut self) -> Vec<(Item, Error)> {
        self.write_session();
        let items: Vec<Item> = self.edits.keys().cloned().collect();
        items
            .into_iter()
            .filter_map(|item| self.write_item(&item).map(|error| (item, error)))
            .collect()
    }

    /// Writes a text if it changed. On failure it stays, to be tried again.
    fn write_item(&mut self, item: &Item) -> Option<Error> {
        let (_, pending) = self.edits.remove(item)?;
        let (error, pending) = match (item, pending) {
            (Item::Note(id), Pending::Note(text)) => {
                let text = text();
                match self.notes.write(id, &text, &ZonedDateTime::now()) {
                    Ok(summary) => {
                        if let Some(summary) = summary {
                            (self.report)(Event::Saved(summary));
                        }
                        return None;
                    }
                    Err(error) => (error, Pending::Note(Box::new(move || text))),
                }
            }
            (Item::File(path), Pending::File { base, text }) => {
                let edit = Edit {
                    path: path.clone(),
                    base: TextFile::clone(&base),
                    edited: text(),
                };
                match self.cache.keep(&edit) {
                    Ok(()) => {
                        (self.report)(Event::Kept(edit.path));
                        return None;
                    }
                    Err(error) => {
                        let text = Box::new(move || edit.edited);
                        (error, Pending::File { base, text })
                    }
                }
            }
            _ => unreachable!("an item is queued with a text of its own kind"),
        };
        let due = Due::retry(Instant::now());
        self.edits.insert(item.clone(), (due, pending));
        Some(error)
    }

    /// The session is a convenience: when it cannot be written, the next
    /// change tries again.
    fn write_session(&mut self) {
        if let Some((_, session)) = self.session.take() {
            let _ = session.save(&self.session_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_ends_the_wait() {
        let start = Instant::now();
        let first = Due::changed(None, start);
        assert_eq!(first.at, start + PAUSE);
        let later = start + Duration::from_millis(300);
        assert_eq!(Due::changed(Some(first), later).at, later + PAUSE);
    }

    #[test]
    fn typing_without_a_pause_does_not_put_it_off_for_ever() {
        let start = Instant::now();
        let mut due = Due::changed(None, start);
        for step in 1..100 {
            due = Due::changed(Some(due), start + Duration::from_millis(100) * step);
        }
        assert_eq!(due.at, start + LONGEST_WAIT);
    }
}
