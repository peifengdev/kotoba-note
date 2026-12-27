//! Search in the files of workspaces, ignored files left out.
//!
//! One thread walks the folders in order, several read and search the files,
//! and what they find is handed on in the order of the walk: the same search
//! gives the same list, and a list that is still growing grows at its end.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel, sync_channel};
use std::sync::{Mutex, PoisonError};

use regex::{Regex, RegexBuilder};

use crate::files;

/// A larger file is most likely generated, or data.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// The longest line that is shown whole after what was found in it.
const MAX_LINE_CHARS: usize = 240;
/// What is shown of a line before the first place in it. More would push the
/// place out of sight.
const LEAD_CHARS: usize = 40;
/// Files the walk may be ahead of the search.
const AHEAD: usize = 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    /// `text` is a regular expression, not the text itself.
    pub regex: bool,
}

/// What to stop at.
#[derive(Clone, Debug)]
pub struct Limits {
    pub matches: usize,
    pub matches_per_file: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            matches: 1000,
            matches_per_file: 100,
        }
    }
}

/// A line with something found in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Counted from 0.
    pub line: usize,
    /// The first place in the whole line, in bytes.
    pub place: Range<usize>,
    /// The line as it is shown: without its indentation, and cut around
    /// the place if it is long.
    pub text: String,
    /// Everything found in `text`, in bytes.
    pub ranges: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatches {
    pub root: PathBuf,
    /// The path from the root.
    pub path: String,
    pub matches: Vec<Match>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: usize,
    pub matches: usize,
    /// It stopped at a limit, so there may be more.
    pub more: bool,
}

/// A query that is ready to be used.
pub struct Matcher {
    regex: Regex,
    /// A text without what is looked for need not be gone through by line.
    /// With a pattern that is not certain: `^` means the start of a line.
    literal: bool,
}

impl Matcher {
    /// The error says what is wrong with the regular expression.
    pub fn new(query: &Query) -> Result<Self, String> {
        let pattern = match query.regex {
            true => query.text.clone(),
            false => regex::escape(&query.text),
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!query.case_sensitive)
            .build()
            .map_err(|error| {
                // The last line has the reason; those above show the pattern.
                let error = error.to_string();
                let reason = error.lines().last().unwrap_or_default();
                reason.trim_start_matches("error: ").to_owned()
            })?;
        Ok(Self {
            regex,
            literal: !query.regex,
        })
    }

    fn find(&self, line: &str) -> Vec<Range<usize>> {
        let found = self.regex.find_iter(line).map(|found| found.range());
        // `a*` also matches the nothing between two letters.
        found.filter(|range| !range.is_empty()).collect()
    }

    pub fn search_text(&self, text: &str, limit: usize) -> Vec<Match> {
        if self.literal && !self.regex.is_match(text) {
            return Vec::new();
        }
        text.lines()
            .enumerate()
            .filter_map(|(ix, line)| {
                let ranges = self.find(line);
                (!ranges.is_empty()).then(|| found(ix, line, ranges))
            })
            .take(limit)
            .collect()
    }

    /// Searches the files of `roots`. `on_file` gets each file with something
    /// in it, on a thread of its own, soon after it is found. Stops soon after
    /// `cancelled` is set.
    pub fn search_files(
        &self,
        roots: &[PathBuf],
        limits: &Limits,
        cancelled: &AtomicBool,
        mut on_file: impl FnMut(FileMatches),
    ) -> Totals {
        let mut totals = Totals::default();
        let stop = AtomicBool::new(false);
        let stopped = || stop.load(Ordering::Relaxed) || cancelled.load(Ordering::Relaxed);
        let (paths, waiting) = sync_channel::<(usize, &Path, PathBuf)>(AHEAD);
        let waiting = Mutex::new(waiting);
        let (sender, searched) = channel();
        // One is left for the interface.
        let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
        let threads = (threads - 1).clamp(1, 8);

        std::thread::scope(|scope| {
            scope.spawn(move || {
                let files = roots.iter().flat_map(|root| {
                    let files = files_in(root, roots);
                    files.map(move |path| (root, path))
                });
                for (ix, (root, path)) in files.enumerate() {
                    if stopped() || paths.send((ix, root, path)).is_err() {
                        return;
                    }
                }
            });
            // The last of the threads drops it, which ends the search.
            let waiting = std::sync::Arc::new(waiting);
            for _ in 0..threads {
                let (sender, waiting) = (sender.clone(), waiting.clone());
                scope.spawn(move || {
                    while let Some((ix, root, path)) = next(&waiting) {
                        if stopped() {
                            return;
                        }
                        let matches = self.search_file(&path, limits.matches_per_file);
                        let found = matches.and_then(|matches| {
                            Some(FileMatches {
                                root: root.to_path_buf(),
                                path: files::relative_to(root, &path)?,
                                matches,
                            })
                        });
                        if sender.send((ix, found)).is_err() {
                            return;
                        }
                    }
                });
            }
            drop((sender, waiting));

            // What was found before a file ahead of it was searched.
            let mut early = BTreeMap::new();
            let mut next = 0;
            for (ix, found) in searched {
                early.insert(ix, found);
                while let Some(found) = early.remove(&next) {
                    next += 1;
                    let Some(mut file) = found else { continue };
                    if stopped() {
                        return;
                    }
                    let room = limits.matches - totals.matches;
                    if file.matches.len() > room {
                        file.matches.truncate(room);
                        totals.more = true;
                    }
                    totals.more |= file.matches.len() == limits.matches_per_file;
                    if !file.matches.is_empty() {
                        totals.files += 1;
                        totals.matches += file.matches.len();
                        on_file(file);
                    }
                    if totals.matches == limits.matches {
                        totals.more = true;
                        stop.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            }
        });
        totals
    }

    /// `None` for a file that is not text, or has nothing in it.
    fn search_file(&self, path: &Path, limit: usize) -> Option<Vec<Match>> {
        let bytes = std::fs::read(path).ok()?;
        if bytes.contains(&0) {
            return None;
        }
        let text = String::from_utf8(bytes).ok()?;
        let matches = self.search_text(&text, limit);
        (!matches.is_empty()).then_some(matches)
    }
}

/// The files of one root in the order of the tree by name. Another root in it
/// is left to its own turn.
fn files_in<'a>(root: &'a Path, roots: &'a [PathBuf]) -> impl Iterator<Item = PathBuf> + 'a {
    let others: Vec<PathBuf> = roots
        .iter()
        .filter(|other| *other != root)
        .cloned()
        .collect();
    files::walk(root)
        .filter_entry(move |entry| {
            entry.file_name() != ".git" && others.iter().all(|other| other != entry.path())
        })
        .max_filesize(Some(MAX_FILE_BYTES))
        .sort_by_file_name(|a, b| a.cmp(b))
        .build()
        .flatten()
        // Reading a pipe or a device could wait for ever.
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(|entry| entry.into_path())
}

fn next<T>(waiting: &Mutex<Receiver<T>>) -> Option<T> {
    let waiting = waiting.lock().unwrap_or_else(PoisonError::into_inner);
    waiting.recv().ok()
}

/// A line as the list shows it.
fn found(line: usize, whole: &str, ranges: Vec<Range<usize>>) -> Match {
    let place = ranges[0].clone();
    let trimmed = whole.trim_end();
    let indent = whole.len() - whole.trim_start().len();
    // What was found can be the spaces themselves.
    let start = indent.min(place.start);
    let end = trimmed.len().max(ranges.last().map_or(0, |last| last.end));

    let lead = whole[start..place.start].char_indices().rev();
    let from = lead
        .take(LEAD_CHARS)
        .last()
        .map_or(place.start, |(at, _)| start + at);
    let to = whole[from..end]
        .char_indices()
        .nth(MAX_LINE_CHARS)
        .map_or(end, |(at, _)| from + at);
    let before = if from > start { "…" } else { "" };
    let after = if to < end { "…" } else { "" };
    let shift = |at: usize| at.clamp(from, to) - from + before.len();
    Match {
        line,
        place,
        ranges: ranges
            .into_iter()
            .map(|range| shift(range.start)..shift(range.end))
            .filter(|range| !range.is_empty())
            .collect(),
        text: format!("{before}{}{after}", &whole[from..to]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(text: &str, case_sensitive: bool, regex: bool, content: &str) -> Vec<Match> {
        let query = Query {
            text: text.to_owned(),
            case_sensitive,
            regex,
        };
        Matcher::new(&query).unwrap().search_text(content, 100)
    }

    fn marked(found: &Match) -> Vec<&str> {
        let ranges = found.ranges.iter();
        ranges.map(|range| &found.text[range.clone()]).collect()
    }

    #[test]
    fn capitals_do_not_count_unless_asked_for() {
        let text = "let grace = GRACE_PERIOD;\nnothing here\n    grace_period(grace)\n";
        let found = search("grace", false, false, text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].line, 0);
        assert_eq!(found[0].text, "let grace = GRACE_PERIOD;");
        assert_eq!(marked(&found[0]), ["grace", "GRACE"]);
        // The indentation is not shown; the place is still that in the file.
        assert_eq!(found[1].line, 2);
        assert_eq!(found[1].text, "grace_period(grace)");
        assert_eq!(marked(&found[1]), ["grace", "grace"]);
        assert_eq!(found[1].place, 4..9);

        let found = search("GRACE", true, false, text);
        assert_eq!(found.len(), 1);
        assert_eq!(marked(&found[0]), ["GRACE"]);
    }

    #[test]
    fn a_pattern_is_a_pattern_only_when_asked_for() {
        let text = "a.b\naxb\nfn(x)\n";
        assert_eq!(search("a.b", false, false, text).len(), 1);
        assert_eq!(search("a.b", false, true, text).len(), 2);
        assert_eq!(search("fn(x)", false, false, text).len(), 1);
        assert_eq!(search("^fn", false, true, text)[0].line, 2);
        // It can match nothing at all, which is not something found.
        assert!(search("x*", false, true, "abc\n").is_empty());
    }

    #[test]
    fn a_wrong_pattern_says_what_is_wrong() {
        let query = Query {
            text: "fn(".into(),
            regex: true,
            ..Default::default()
        };
        let error = Matcher::new(&query).err().unwrap();
        assert_eq!(error, "unclosed group");
    }

    #[test]
    fn a_long_line_is_cut_around_what_was_found() {
        let line = format!("{}NEEDLE{}", "a".repeat(1000), "b".repeat(1000));
        let found = &search("needle", false, false, &line)[0];
        assert!(found.text.chars().count() <= MAX_LINE_CHARS + 2);
        assert!(found.text.starts_with('…') && found.text.ends_with('…'));
        assert_eq!(marked(found), ["NEEDLE"]);
        assert_eq!(found.place, 1000..1006);

        let line = format!("{}針{}", "中".repeat(500), "文".repeat(500));
        assert_eq!(marked(&search("針", false, false, &line)[0]), ["針"]);

        // Longer than what is shown.
        let line = "x".repeat(1000);
        let found = &search("x+", false, true, &line)[0];
        assert_eq!(found.ranges.len(), 1);
        assert!(found.text.ends_with('…'));
    }

    #[test]
    fn spaces_can_be_looked_for() {
        let found = search("  ", false, false, "    indented  ");
        assert_eq!(found[0].text, "    indented  ");
        assert_eq!(marked(&found[0]), ["  ", "  ", "  "]);
    }

    #[test]
    fn a_text_is_searched_up_to_the_limit() {
        let query = Query {
            text: "hit".into(),
            ..Default::default()
        };
        let found = Matcher::new(&query)
            .unwrap()
            .search_text(&"hit\n".repeat(500), 20);
        assert_eq!(found.len(), 20);
    }
}
