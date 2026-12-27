//! Tells when files in the workspaces change.
//!
//! Other programs, coding agents above all, write in bursts. The events of
//! one burst are collected into one notice.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use notify::{EventKind, PathOp, RecommendedWatcher, Watcher as _};

use crate::{Error, Result, save};

/// A notice names at most this many paths.
const MAX_PATHS: usize = 256;

#[derive(Clone, Debug)]
pub struct WatchOptions {
    /// A burst is over after this much quiet.
    pub quiet: Duration,
    /// A burst without a pause is reported this often.
    pub longest_wait: Duration,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(250),
            longest_wait: Duration::from_secs(2),
        }
    }
}

/// A folder to watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    /// With everything below it, or only what is directly in it.
    pub deep: bool,
}

/// What changed in one folder during a burst.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub root: PathBuf,
    /// Nothing in `.git`, which changes all the time and is not shown.
    pub paths: Vec<PathBuf>,
    /// There were more, so `paths` is not complete.
    pub overflow: bool,
}

pub struct Watcher {
    inner: RecommendedWatcher,
    roots: Arc<Mutex<Vec<Root>>>,
}

impl Watcher {
    /// `on_change` is called on a thread of the watcher.
    pub fn new(
        options: WatchOptions,
        on_change: impl FnMut(Change) + Send + 'static,
    ) -> Result<Self> {
        let roots: Arc<Mutex<Vec<Root>>> = Arc::default();
        let (sender, receiver) = mpsc::channel::<PathBuf>();
        let inner = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else {
                return;
            };
            // Reading is not a change.
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            for path in event.paths {
                let _ = sender.send(path);
            }
        })
        .map_err(watch_error)?;
        let thread_roots = roots.clone();
        std::thread::Builder::new()
            .name("watch".into())
            .spawn(move || collect(receiver, thread_roots, options, on_change))
            .expect("the system can start a thread");
        Ok(Self { inner, roots })
    }

    /// Watches these folders and no others. One that is not there is left out;
    /// setting the same folders again tries it again.
    pub fn set(&mut self, wanted: Vec<Root>) {
        let current = self.roots();
        let gone = current
            .iter()
            .filter(|root| !wanted.contains(root) || !root.path.is_dir())
            .map(|root| root.path.clone());
        let new = wanted
            .iter()
            .filter(|root| !current.contains(root) && root.path.is_dir());
        // In one batch: each one apart would restart the system's stream.
        let mut steps: Vec<PathOp> = gone.map(PathOp::unwatch).collect();
        steps.extend(new.map(|root| {
            if root.deep {
                PathOp::watch_recursive(&root.path)
            } else {
                PathOp::watch_non_recursive(&root.path)
            }
        }));
        let mut failed: Vec<PathBuf> = Vec::new();
        while !steps.is_empty() {
            let Err(error) = self.inner.update_paths(steps) else {
                break;
            };
            if let Some(PathOp::Watch(path, _)) = &error.origin {
                failed.push(path.clone());
            }
            steps = error.remaining;
        }
        let watched = wanted
            .into_iter()
            .filter(|root| root.path.is_dir() && !failed.contains(&root.path))
            .collect();
        *self.roots.lock().unwrap_or_else(PoisonError::into_inner) = watched;
    }

    pub fn roots(&self) -> Vec<Root> {
        self.roots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn watch_error(error: notify::Error) -> Error {
    let path = error.paths.first().cloned().unwrap_or_default();
    Error::io(path)(std::io::Error::other(error.to_string()))
}

/// The watched folder a path is reported under: the closest one above it.
/// `None` for what nobody needs to hear about.
fn route<'a>(roots: &'a [Root], path: &Path) -> Option<&'a Path> {
    if save::is_temporary(path) {
        return None;
    }
    let root = roots
        .iter()
        .filter(|root| path.starts_with(&root.path))
        .max_by_key(|root| root.path.components().count())?;
    let inside = path.strip_prefix(&root.path).ok()?;
    let in_git = inside.components().any(|part| part.as_os_str() == ".git");
    (!in_git).then_some(root.path.as_path())
}

struct Burst {
    paths: Vec<PathBuf>,
    overflow: bool,
    since: Instant,
    last: Instant,
}

impl Burst {
    fn over(&self, options: &WatchOptions) -> Instant {
        (self.last + options.quiet).min(self.since + options.longest_wait)
    }
}

fn collect(
    receiver: mpsc::Receiver<PathBuf>,
    roots: Arc<Mutex<Vec<Root>>>,
    options: WatchOptions,
    mut on_change: impl FnMut(Change),
) {
    let mut bursts: HashMap<PathBuf, Burst> = HashMap::new();
    loop {
        let next = bursts.values().map(|burst| burst.over(&options)).min();
        let received = match next {
            Some(over) => receiver.recv_timeout(over.saturating_duration_since(Instant::now())),
            None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match received {
            Ok(path) => {
                let roots = roots.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(root) = route(&roots, &path) {
                    let now = Instant::now();
                    let burst = bursts.entry(root.to_path_buf()).or_insert(Burst {
                        paths: Vec::new(),
                        overflow: false,
                        since: now,
                        last: now,
                    });
                    burst.last = now;
                    if burst.paths.contains(&path) {
                        // Already in it.
                    } else if burst.paths.len() < MAX_PATHS {
                        burst.paths.push(path);
                    } else {
                        burst.overflow = true;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // The watcher is gone.
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        for (root, burst) in bursts.extract_if(|_, burst| burst.over(&options) <= now) {
            on_change(Change {
                root,
                paths: burst.paths,
                overflow: burst.overflow,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_belongs_to_the_closest_folder() {
        let root = |path: &str| Root {
            path: path.into(),
            deep: true,
        };
        let roots = [root("/work"), root("/work/web")];
        let routed = |path: &str| route(&roots, Path::new(path)).map(|root| root.to_owned());
        assert_eq!(routed("/work/a.md"), Some("/work".into()));
        assert_eq!(routed("/work/web/a.md"), Some("/work/web".into()));
        assert_eq!(routed("/work/website/a.md"), Some("/work".into()));
        assert_eq!(routed("/elsewhere/a.md"), None);
    }

    #[test]
    fn git_and_temporary_files_do_not_count() {
        let roots = [Root {
            path: "/work".into(),
            deep: true,
        }];
        assert_eq!(route(&roots, Path::new("/work/.git/index")), None);
        assert_eq!(route(&roots, Path::new("/work/sub/.git/HEAD")), None);
        assert_eq!(route(&roots, Path::new("/work/.a.md.kotoba-note-12")), None);
        assert!(route(&roots, Path::new("/work/.gitignore")).is_some());
    }
}
