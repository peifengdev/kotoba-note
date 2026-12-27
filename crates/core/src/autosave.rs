//! Writes notes and the session while the user works.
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
    /// The text is kept in memory and tried again.
    SaveFailed(NoteId, Error),
    /// Deleted by the user, or empty when its tab closed.
    Removed(NoteId),
    DeleteFailed(NoteId, Error),
}

/// Gives the text when it is time to write. An editor can hand over a cheap
/// copy of its own structure on every keystroke this way.
type Text = Box<dyn FnOnce() -> String + Send>;

enum Message {
    List,
    Edit(NoteId, Text),
    Session(Session),
    Closed(NoteId),
    Delete(NoteId),
    /// Write everything now. The sender gets what could not be written.
    Flush(Option<Sender<Vec<(NoteId, Error)>>>),
}

/// The handle to the thread. Dropping it writes what is left.
pub struct Autosave {
    messages: Option<Sender<Message>>,
    thread: Option<JoinHandle<()>>,
}

impl Autosave {
    pub fn start(
        notes: Arc<Notes>,
        session_path: PathBuf,
        report: impl Fn(Event) + Send + 'static,
    ) -> Self {
        let (sender, receiver) = channel();
        let worker = Worker {
            notes,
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
        self.send(Message::Edit(id, Box::new(text)));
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

    /// Writes everything now, without waiting for it.
    pub fn flush_soon(&self) {
        self.send(Message::Flush(None));
    }

    /// Writes everything and waits for it. Returns what could not be written.
    pub fn flush(&self) -> Vec<(NoteId, Error)> {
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
    session_path: PathBuf,
    report: Box<dyn Fn(Event) + Send>,
    edits: HashMap<NoteId, (Due, Text)>,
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
            Message::Edit(id, text) => {
                let earlier = self.edits.get(&id).map(|(due, _)| *due);
                let due = Due::changed(earlier, Instant::now());
                self.edits.insert(id, (due, text));
            }
            Message::Session(session) => {
                let earlier = self.session.as_ref().map(|(due, _)| *due);
                self.session = Some((Due::changed(earlier, Instant::now()), session));
            }
            Message::Closed(id) => {
                if self.write_note(&id).is_none()
                    && let Ok(true) = self.notes.discard_if_empty(&id)
                {
                    (self.report)(Event::Removed(id));
                }
            }
            Message::Delete(id) => {
                let failure = self.write_note(&id).or_else(|| self.notes.trash(&id).err());
                (self.report)(match failure {
                    None => Event::Removed(id),
                    Some(error) => Event::DeleteFailed(id, error),
                });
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
        let due: Vec<NoteId> = self
            .edits
            .iter()
            .filter(|(_, (due, _))| due.at <= now)
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            self.report_failure(id);
        }
        if self.session.as_ref().is_some_and(|(due, _)| due.at <= now) {
            self.write_session();
        }
    }

    fn write_all(&mut self) -> Vec<(NoteId, Error)> {
        self.write_session();
        let ids: Vec<NoteId> = self.edits.keys().cloned().collect();
        ids.into_iter()
            .filter_map(|id| self.write_note(&id).map(|error| (id, error)))
            .collect()
    }

    /// Writes one note and reports it if that fails.
    fn report_failure(&mut self, id: NoteId) {
        if let Some(error) = self.write_note(&id) {
            (self.report)(Event::SaveFailed(id, error));
        }
    }

    /// Writes the note if it changed. On failure the text stays, to be tried
    /// again.
    fn write_note(&mut self, id: &NoteId) -> Option<Error> {
        let (_, text) = self.edits.remove(id)?;
        let text = text();
        match self.notes.write(id, &text, &ZonedDateTime::now()) {
            Ok(summary) => {
                if let Some(summary) = summary {
                    (self.report)(Event::Saved(summary));
                }
                None
            }
            Err(error) => {
                let text: Text = Box::new(move || text);
                self.edits
                    .insert(id.clone(), (Due::retry(Instant::now()), text));
                Some(error)
            }
        }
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
