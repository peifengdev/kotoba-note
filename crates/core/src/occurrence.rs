//! ⌘D: selects the next place where the selected text occurs, beside the
//! places that are selected already. ⌃⌘G: selects all of them.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

/// What to select next, given the selections in bytes with the newest one
/// first. `None` when there is nothing more to select.
///
/// Without a selection it is the word at the cursor.
pub fn select_next(text: &str, selections: &[Range<usize>]) -> Option<Range<usize>> {
    let newest = selections.first()?;
    if newest.is_empty() {
        return word_at(text, newest.start);
    }
    let wanted = text.get(newest.clone())?;
    let is_free = |found: &Range<usize>| {
        let mut others = selections.iter();
        others.all(|other| found.end <= other.start || other.end <= found.start)
    };
    let from = |start: usize| {
        let rest = text[start..].match_indices(wanted);
        rest.map(move |(at, _)| start + at..start + at + wanted.len())
    };
    // To the end, and then on from the start.
    from(newest.end)
        .chain(from(0).take_while(|found| found.start < newest.start))
        .find(is_free)
}

/// Every place with the text of the newest selection, that one first. Empty
/// when there is nothing to select.
///
/// Without a selection it is about the word at the cursor.
pub fn select_all(text: &str, selections: &[Range<usize>]) -> Vec<Range<usize>> {
    let newest = match selections.first() {
        Some(cursor) if cursor.is_empty() => word_at(text, cursor.start),
        newest => newest.cloned(),
    };
    let Some(newest) = newest else {
        return Vec::new();
    };
    let wanted = &text[newest.clone()];
    let others = [0..newest.start, newest.end..text.len()];
    let others = others.into_iter().flat_map(|part| {
        let found = text[part.clone()].match_indices(wanted);
        found.map(move |(at, _)| part.start + at..part.start + at + wanted.len())
    });
    std::iter::once(newest.clone()).chain(others).collect()
}

/// The word around a place, or the one that ends there.
fn word_at(text: &str, place: usize) -> Option<Range<usize>> {
    let start = text.get(..place)?.rfind('\n').map_or(0, |at| at + 1);
    let end = text[place..].find('\n').map_or(text.len(), |at| place + at);
    let words = text[start..end].unicode_word_indices();
    words
        .map(|(at, word)| start + at..start + at + word.len())
        .take_while(|word| word.start <= place)
        .filter(|word| place <= word.end)
        .last()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses the key this many times, and returns every place selected.
    fn only(range: Range<usize>) -> Vec<Range<usize>> {
        vec![range]
    }

    fn press(text: &str, start: Range<usize>, times: usize) -> Vec<Range<usize>> {
        let mut selections = vec![start];
        for _ in 0..times {
            let Some(next) = select_next(text, &selections) else {
                break;
            };
            selections.retain(|selection| !selection.is_empty());
            selections.insert(0, next);
        }
        selections
    }

    #[test]
    fn first_the_word_and_then_each_next_one() {
        let text = "let cat = 1;\nuse cat, concat;\n";
        assert_eq!(press(text, 5..5, 1), only(4..7));
        // The cursor may be at the end of the word.
        assert_eq!(press(text, 7..7, 1), only(4..7));
        assert_eq!(press(text, 5..5, 2), [17..20, 4..7]);
        assert_eq!(press(text, 5..5, 9), [25..28, 17..20, 4..7]);
    }

    #[test]
    fn all_of_them_at_once() {
        let text = "let cat = 1;\nuse cat, concat;\n";
        assert_eq!(select_all(text, &only(5..5)), [4..7, 17..20, 25..28]);
        // The one that was selected stays the newest.
        assert_eq!(select_all(text, &only(17..20)), [17..20, 4..7, 25..28]);
        assert_eq!(select_all("aaaaa", &only(1..3)), [1..3, 3..5]);
        assert!(select_all("a  b", &only(2..2)).is_empty());
    }

    #[test]
    fn it_goes_on_from_the_start() {
        assert_eq!(press("ab ab ab", 6..8, 9), [3..5, 0..2, 6..8]);
    }

    #[test]
    fn places_do_not_overlap() {
        assert_eq!(press("aaaaa", 1..3, 9), [3..5, 1..3]);
    }

    #[test]
    fn capitals_count() {
        assert_eq!(press("Cat cat", 0..3, 9), only(0..3));
    }

    #[test]
    fn there_may_be_no_word() {
        assert_eq!(select_next("a  b", &only(2..2)), None);
        assert_eq!(select_next("", &only(0..0)), None);
        assert_eq!(select_next("one\n\ntwo", &only(4..4)), None);
    }

    #[test]
    fn other_scripts() {
        let text = "カフェ と カフェ";
        assert_eq!(press(text, 3..3, 2), [14..23, 0..9]);
    }
}
