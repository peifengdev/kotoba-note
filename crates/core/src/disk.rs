//! What a file on disk means for a text that is being edited.

use similar::{Algorithm, DiffOp, TextMerge, capture_diff_slices};

use crate::files::{NotEditable, TextFile};

/// The state of the file, seen from the text in the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disk {
    /// The file is as it was read.
    Unchanged,
    /// The file has changed, and nothing in the editor is missing from it: the
    /// editor takes this over.
    Reload(TextFile),
    /// There are edits, and saving can keep both sides.
    Merges,
    /// There are edits, and both sides changed the same lines, in this many
    /// places.
    Conflicts(usize),
    Deleted,
    /// The file has become something that is not edited here.
    NotEditable(NotEditable),
}

/// Compares the text in the editor with the file on disk. `base` is the file
/// as it was read, before the edits.
pub fn compare(base: &TextFile, edited: &str, on_disk: Result<TextFile, NotEditable>) -> Disk {
    let disk = match on_disk {
        Ok(disk) => disk,
        Err(NotEditable::Missing) => return Disk::Deleted,
        Err(reason) => return Disk::NotEditable(reason),
    };
    if disk == *base {
        return Disk::Unchanged;
    }
    // Without edits there is nothing to lose. The same goes for edits that
    // have reached the disk: another program wrote the same, or the app was
    // stopped right after a save.
    if edited == base.text || edited == disk.text {
        return Disk::Reload(disk);
    }
    match merge(&base.text, edited, &disk.text) {
        Ok(merged) if merged == disk.text => Disk::Reload(disk),
        Ok(_) => Disk::Merges,
        Err(places) => Disk::Conflicts(places),
    }
}

/// Joins two edited versions of `base` by line. The error is the number of
/// places where both changed the same lines.
pub(crate) fn merge(base: &str, mine: &str, theirs: &str) -> Result<String, usize> {
    let merge = TextMerge::from_lines(base, mine, theirs);
    if merge.is_conflicted() {
        Err(merge.conflict_count())
    } else {
        Ok(merge.to_string())
    }
}

/// Where the lines of a text are in a changed version of it, so that a cursor
/// can stay on its line.
pub struct LineMap(Vec<DiffOp>);

impl LineMap {
    pub fn new(old: &str, new: &str) -> Self {
        let lines = |text| str::split_inclusive(text, '\n').collect::<Vec<&str>>();
        Self(capture_diff_slices(
            Algorithm::Histogram,
            &lines(old),
            &lines(new),
        ))
    }

    /// Both count from 0. A line that is gone maps to where it was.
    pub fn line(&self, old: usize) -> usize {
        for op in &self.0 {
            let (before, after) = (op.old_range(), op.new_range());
            if before.contains(&old) {
                let last = after.end.saturating_sub(1).max(after.start);
                return (after.start + (old - before.start)).min(last);
            }
        }
        // The empty line after the last line break.
        self.0.last().map_or(old, |op| {
            op.new_range().end + (old - op.old_range().end.min(old))
        })
    }
}
