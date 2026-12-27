//! Matching a typed text against names, for Go to. The letters must appear in
//! order, not next to each other; matches at the start of words and in one
//! piece rank higher.

/// How well a name matches, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    /// The byte offsets of the matched characters, in order.
    pub positions: Vec<usize>,
}

const EACH: i32 = 1;
const NEXT_TO_THE_LAST: i32 = 8;
const START_OF_NAME: i32 = 10;
const START_OF_WORD: i32 = 7;
/// Finding everything in the file's own name beats finding it along the path.
const IN_FILE_NAME: i32 = 60;

/// Every word of `query` has to be in `text`, in any order. An empty query
/// matches everything equally.
pub fn matches(query: &str, text: &str) -> Option<Match> {
    let text: Vec<(usize, char)> = text.char_indices().collect();
    all_words(query, |word| one_word(word, &text))
}

/// The same for a path with `/` in it.
pub fn matches_path(query: &str, path: &str) -> Option<Match> {
    let text: Vec<(usize, char)> = path.char_indices().collect();
    let name = text
        .iter()
        .rposition(|(_, c)| *c == '/')
        .map_or(0, |ix| ix + 1);
    all_words(query, |word| {
        one_word(word, &text[name..])
            .map(|found| Match {
                score: found.score + IN_FILE_NAME,
                ..found
            })
            .or_else(|| one_word(word, &text))
    })
}

fn all_words(query: &str, find: impl Fn(&str) -> Option<Match>) -> Option<Match> {
    let mut all = Match {
        score: 0,
        positions: Vec::new(),
    };
    for word in query.split_whitespace() {
        let found = find(word)?;
        all.score += found.score;
        all.positions.extend(found.positions);
    }
    all.positions.sort_unstable();
    all.positions.dedup();
    Some(all)
}

/// Case is ignored. One character stays one character, so that positions keep
/// their meaning.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn one_word(word: &str, text: &[(usize, char)]) -> Option<Match> {
    let word: Vec<char> = word.chars().map(fold).collect();
    let folded: Vec<char> = text.iter().map(|(_, c)| fold(*c)).collect();

    // Most names do not match at all; find that out cheaply.
    let mut rest = folded.iter();
    if !word.iter().all(|wanted| rest.any(|c| c == wanted)) {
        return None;
    }

    // `best[i][j]`: the best score with character `i` of the word at place `j`
    // of the text, and the place of the character before it.
    let mut best: Vec<Vec<Option<(i32, usize)>>> = Vec::with_capacity(word.len());
    for (i, wanted) in word.iter().enumerate() {
        let mut row = vec![None; text.len()];
        // The best place for the character before, not next to this one.
        let mut earlier: Option<(i32, usize)> = None;
        for (j, slot) in row.iter_mut().enumerate() {
            if i > 0 && j >= 2 {
                let candidate = best[i - 1][j - 2].map(|(score, _)| (score, j - 2));
                earlier = earlier.max(candidate);
            }
            if folded[j] != *wanted {
                continue;
            }
            let here = EACH + place_bonus(text, j);
            *slot = if i == 0 {
                Some((here, j))
            } else {
                let adjacent = (j >= 1)
                    .then(|| best[i - 1][j - 1])
                    .flatten()
                    .map(|(score, _)| (score + NEXT_TO_THE_LAST, j - 1));
                adjacent
                    .max(earlier)
                    .map(|(score, from)| (score + here, from))
            };
        }
        best.push(row);
    }

    let last = best.last()?;
    let (mut at, score) = last
        .iter()
        .enumerate()
        .filter_map(|(j, slot)| slot.map(|(score, _)| (j, score)))
        // The first of several equally good ones.
        .max_by_key(|(j, score)| (*score, std::cmp::Reverse(*j)))?;
    let mut positions = Vec::with_capacity(word.len());
    for row in best.iter().rev() {
        positions.push(text[at].0);
        at = row[at]?.1;
    }
    positions.reverse();
    Some(Match { score, positions })
}

fn place_bonus(text: &[(usize, char)], j: usize) -> i32 {
    let Some(before) = j.checked_sub(1).map(|j| text[j].1) else {
        return START_OF_NAME;
    };
    let here = text[j].1;
    let new_word = !before.is_alphanumeric() && here.is_alphanumeric();
    let hump = before.is_lowercase() && here.is_uppercase();
    if new_word || hump { START_OF_WORD } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names that match, the best first.
    fn ranked<'a>(query: &str, names: &[&'a str]) -> Vec<&'a str> {
        let mut found: Vec<(i32, &str)> = names
            .iter()
            .filter_map(|name| Some((matches_path(query, name)?.score, *name)))
            .collect();
        found.sort_by_key(|(score, name)| (std::cmp::Reverse(*score), name.len()));
        found.into_iter().map(|(_, name)| name).collect()
    }

    #[test]
    fn the_letters_must_appear_in_order() {
        assert_eq!(matches("pln", "PLAN.md").unwrap().positions, [0, 1, 3]);
        assert!(matches("nalp", "PLAN.md").is_none());
        assert!(matches("plans", "PLAN.md").is_none());
        assert_eq!(matches("", "PLAN.md").unwrap().score, 0);
    }

    #[test]
    fn a_file_name_beats_a_folder_and_a_whole_word_beats_scattered_letters() {
        assert_eq!(
            ranked(
                "plan",
                &[
                    "plan/readme.md",
                    "src/LessonPlan.swift",
                    "docs/PLAN.md",
                    "people/landing.txt",
                    "other.txt",
                ]
            ),
            [
                "docs/PLAN.md",
                "src/LessonPlan.swift",
                "plan/readme.md",
                "people/landing.txt",
            ]
        );
    }

    #[test]
    fn the_first_letters_of_words_find_a_name() {
        assert_eq!(matches("lp", "LessonPlan").unwrap().positions, [0, 6]);
        let found = matches_path("sm", "src/app/some_main").unwrap();
        assert_eq!(found.positions, [8, 13]);
    }

    #[test]
    fn words_match_in_any_order_and_along_the_path() {
        let found = matches_path("web plan", "studio-web/PLAN.md").unwrap();
        assert_eq!(found.positions, [7, 8, 9, 11, 12, 13, 14]);
        assert!(matches_path("web task", "studio-web/PLAN.md").is_none());
        assert!(matches_path("web/pl", "studio-web/PLAN.md").is_some());
    }

    #[test]
    fn positions_are_byte_offsets() {
        let title = "打ち合わせメモ：音声パック";
        let found = matches("音声", title).unwrap();
        let start = title.find("音声").unwrap();
        assert_eq!(found.positions, [start, start + 3]);
    }
}
