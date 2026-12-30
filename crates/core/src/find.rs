//! ⌘F: finds the places of a text in the one that is open.

use std::ops::Range;

use regex::RegexBuilder;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case_sensitive: bool,
    /// Not inside a longer word.
    pub whole_word: bool,
}

impl Query {
    /// Every place in `text`, in bytes and in order. They do not overlap.
    pub fn find(&self, text: &str) -> Vec<Range<usize>> {
        if self.text.is_empty() {
            return Vec::new();
        }
        let pattern = RegexBuilder::new(&regex::escape(&self.text))
            .case_insensitive(!self.case_sensitive)
            .build();
        // Only a query of several megabytes is refused.
        let Ok(pattern) = pattern else {
            return Vec::new();
        };
        let found = pattern.find_iter(text).map(|found| found.range());
        found
            .filter(|place| !self.whole_word || is_whole_word(text, place))
            .collect()
    }
}

fn is_whole_word(text: &str, place: &Range<usize>) -> bool {
    let is_word = |char: char| char.is_alphanumeric() || char == '_';
    let before = text[..place.start].chars().next_back();
    let after = text[place.end..].chars().next();
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

/// Which of the places is the first at or after an offset. After the last one
/// it goes on from the start.
pub fn first_from(places: &[Range<usize>], offset: usize) -> usize {
    let ix = places.partition_point(|place| place.start < offset);
    if ix < places.len() { ix } else { 0 }
}

/// Which of the places is the last one before an offset. Before the first one
/// it goes on from the end.
pub fn last_before(places: &[Range<usize>], offset: usize) -> usize {
    let after = places.partition_point(|place| place.end < offset);
    after
        .checked_sub(1)
        .unwrap_or(places.len().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(place: Range<usize>) -> Vec<Range<usize>> {
        vec![place]
    }

    fn find(text: &str, case_sensitive: bool, whole_word: bool, inside: &str) -> Vec<Range<usize>> {
        let query = Query {
            text: text.into(),
            case_sensitive,
            whole_word,
        };
        query.find(inside)
    }

    #[test]
    fn capitals_count_when_asked() {
        assert_eq!(find("cat", false, false, "Cat cat"), [0..3, 4..7]);
        assert_eq!(find("cat", true, false, "Cat cat"), only(4..7));
        assert_eq!(find("É", false, false, "é"), only(0..2));
    }

    #[test]
    fn a_query_is_not_a_pattern() {
        assert_eq!(find("a.b", false, false, "axb a.b"), only(4..7));
        assert_eq!(find("(", false, false, "f(x)"), only(1..2));
        assert_eq!(find("a\nb", false, false, "a\nb"), only(0..3));
        assert!(find("", false, false, "text").is_empty());
    }

    #[test]
    fn a_whole_word_has_no_letters_beside_it() {
        let text = "cat concat cat_1 (cat) cat";
        assert_eq!(find("cat", false, true, text), [0..3, 18..21, 23..26]);
        assert_eq!(find("(cat)", false, true, text), only(17..22));
        assert_eq!(find("猫", false, true, "猫 子猫"), only(0..3));
    }

    #[test]
    fn other_scripts() {
        assert_eq!(
            find("カフェ", false, false, "カフェとカフェ"),
            [0..9, 12..21]
        );
    }

    #[test]
    fn it_goes_round() {
        let places = [2..4, 6..8];
        assert_eq!(first_from(&places, 0), 0);
        assert_eq!(first_from(&places, 2), 0);
        assert_eq!(first_from(&places, 3), 1);
        assert_eq!(first_from(&places, 7), 0);
        assert_eq!(first_from(&[], 7), 0);
        assert_eq!(last_before(&places, 9), 1);
        // At the end of a place it is the one before that.
        assert_eq!(last_before(&places, 8), 0);
        assert_eq!(last_before(&places, 4), 1);
        assert_eq!(last_before(&[], 7), 0);
    }
}
