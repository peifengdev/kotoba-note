//! Whole lines: what is copied and cut without a selection, and a selection
//! taken apart into its lines.

use std::ops::Range;

/// The lines with a cursor in them, each once and in order. The line break
/// belongs to the line. The empty line at the end of a text has none, and is
/// left out.
pub fn with_cursors(text: &str, cursors: &[usize]) -> Vec<Range<usize>> {
    let mut lines: Vec<Range<usize>> = cursors
        .iter()
        .map(|cursor| {
            let end = text[*cursor..].find('\n');
            line_start(text, *cursor)..end.map_or(text.len(), |at| cursor + at + 1)
        })
        .collect();
    lines.sort_by_key(|line| line.start);
    lines.dedup();
    lines.retain(|line| !line.is_empty());
    lines
}

/// The text of whole lines. Each ends with a line break, also the last one of
/// the text.
pub fn copy(text: &str, lines: &[Range<usize>]) -> String {
    let mut copied = String::new();
    for line in lines {
        copied += &text[line.clone()];
        if !copied.ends_with('\n') {
            copied.push('\n');
        }
    }
    copied
}

/// One change to a text, and where the cursors are after it.
#[derive(Debug, PartialEq, Eq)]
pub struct Pasted {
    pub range: Range<usize>,
    pub text: String,
    pub cursors: Vec<usize>,
}

/// Puts whole lines above the line of each cursor, which stays where it is in
/// its line. When there are as many as cursors, each gets one of them.
pub fn paste_above(text: &str, cursors: &[usize], copied: &str) -> Pasted {
    let mut starts: Vec<usize> = cursors.iter().map(|at| line_start(text, *at)).collect();
    starts.sort();
    starts.dedup();
    let lines: Vec<&str> = copied.split_inclusive('\n').collect();
    let for_line = |ix: usize| match lines.len() == starts.len() {
        true => lines[ix],
        false => copied,
    };
    let range = starts.first().copied().unwrap_or(0)..starts.last().copied().unwrap_or(0);
    let mut new = String::new();
    let mut from = range.start;
    for (ix, start) in starts.iter().enumerate() {
        new += &text[from..*start];
        new += for_line(ix);
        from = *start;
    }
    let moved = |cursor: &usize| {
        let above = starts.iter().take_while(|start| *start <= cursor);
        cursor
            + (0..above.count())
                .map(|ix| for_line(ix).len())
                .sum::<usize>()
    };
    Pasted {
        range,
        text: new,
        cursors: cursors.iter().map(moved).collect(),
    }
}

/// Where the line of a place starts.
fn line_start(text: &str, place: usize) -> usize {
    text[..place].rfind('\n').map_or(0, |at| at + 1)
}

/// The same selections with one for each line, in order. A line that is only
/// reached, with nothing of it selected, is left out.
pub fn split(text: &str, selections: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    for selection in selections {
        let mut start = selection.start;
        let selected = &text[selection.clone()];
        for line in selected.split_inclusive('\n') {
            parts.push(start..start + line.trim_end_matches('\n').len());
            start += line.len();
        }
        if selected.is_empty() {
            parts.push(selection.clone());
        }
    }
    parts.sort_by_key(|part| part.start);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copied(text: &str, cursors: &[usize]) -> String {
        copy(text, &with_cursors(text, cursors))
    }

    #[test]
    fn a_cursor_stands_for_its_line() {
        let text = "one\ntwo\n\nfour";
        assert_eq!(copied(text, &[0]), "one\n");
        // At the end of the line it is still in it.
        assert_eq!(copied(text, &[3]), "one\n");
        assert_eq!(copied(text, &[4]), "two\n");
        assert_eq!(copied(text, &[8]), "\n");
        assert_eq!(with_cursors(text, &[10]), vec![9..13]);
    }

    #[test]
    fn the_last_line_gets_a_line_break() {
        assert_eq!(copied("one\nfour", &[8]), "four\n");
        // There is no line after the last line break.
        assert_eq!(copied("one\n", &[4]), "");
        assert_eq!(copied("", &[0]), "");
    }

    #[test]
    fn several_cursors_in_a_line_are_one() {
        let text = "one\ntwo\n三\n";
        assert_eq!(copied(text, &[8, 1, 2]), "one\n三\n");
    }

    /// The text after pasting, with a bar at each cursor.
    fn pasted(text: &str, cursors: &[usize], copied: &str) -> String {
        let pasted = paste_above(text, cursors, copied);
        let mut text = text.to_owned();
        text.replace_range(pasted.range, &pasted.text);
        let mut cursors = pasted.cursors;
        cursors.sort();
        for cursor in cursors.iter().rev() {
            text.insert(*cursor, '|');
        }
        text
    }

    #[test]
    fn lines_are_pasted_above_the_line_of_the_cursor() {
        assert_eq!(pasted("one\ntwo", &[5], "x\n"), "one\nx\nt|wo");
        assert_eq!(pasted("one", &[3], "x\ny\n"), "x\ny\none|");
        assert_eq!(pasted("one\n", &[4], "x\n"), "one\nx\n|");
        assert_eq!(pasted("", &[0], "x\n"), "x\n|");
    }

    #[test]
    fn several_cursors_get_a_line_each_or_all_of_them() {
        let text = "one\ntwo\nthree";
        assert_eq!(pasted(text, &[9, 1], "x\ny\n"), "x\no|ne\ntwo\ny\nt|hree");
        assert_eq!(pasted(text, &[1, 5], "x\n"), "x\no|ne\nx\nt|wo\nthree");
        // Two in one line are one place to paste.
        assert_eq!(pasted(text, &[1, 2], "x\n"), "x\no|n|e\ntwo\nthree");
    }

    #[test]
    fn a_selection_comes_apart_into_lines() {
        let text = "one\ntwo\n\nfour\n";
        assert_eq!(
            split(text, &[1..11, 13..13]),
            [1..3, 4..7, 8..8, 9..11, 13..13]
        );
        // Whole lines end at the start of the next one.
        assert_eq!(split(text, &[0..8, 9..10]), [0..3, 4..7, 9..10]);
        assert_eq!(split(text, &[2..2, 0..1]), [0..1, 2..2]);
    }
}
