//! What the app needs to know about a Markdown text beside its picture: which
//! lines belong to which block, where the headings are, and which line is a
//! task.

use std::collections::HashMap;
use std::ops::Range;
use std::panic::AssertUnwindSafe;

use markdown::ParseOptions;
use markdown::mdast::Node;

/// The top-level blocks of a text and its headings. The preview shows one row
/// for each block, so this says where a line of the source is in the preview.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// The line each block starts on, counting from 0.
    blocks: Vec<usize>,
    headings: Vec<Heading>,
    /// The number of lines.
    lines: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Heading {
    slug: String,
    line: usize,
}

impl Outline {
    pub fn of(text: &str) -> Self {
        let mut outline = Self {
            lines: text.split('\n').count(),
            ..Default::default()
        };
        let Some(Node::Root(root)) = parse(text) else {
            return outline;
        };
        let mut slugs = Slugs::default();
        for node in &root.children {
            // The preview moves footnotes to its end.
            if !matches!(node, Node::FootnoteDefinition(_)) {
                outline.blocks.push(first_line(node));
            }
            find_headings(node, &mut slugs, &mut outline.headings);
        }
        outline
    }

    /// The number of blocks. The preview may show more: footnotes, at its end.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// The block a line is in, and how far down in it from 0 to 1. The empty
    /// lines after a block belong to it.
    pub fn place(&self, line: f64) -> Option<(usize, f64)> {
        let ix = self
            .blocks
            .partition_point(|start| *start as f64 <= line)
            .saturating_sub(1);
        let lines = self.lines_of(ix)?;
        let part = (line - lines.start as f64) / lines.len() as f64;
        Some((ix, part.clamp(0., 1.)))
    }

    /// The line at a place in a block. The opposite of [`Self::place`].
    pub fn line(&self, block: usize, part: f64) -> f64 {
        match self.lines_of(block) {
            Some(lines) => lines.start as f64 + part.clamp(0., 1.) * lines.len() as f64,
            None => self.lines as f64,
        }
    }

    fn lines_of(&self, block: usize) -> Option<Range<usize>> {
        let start = *self.blocks.get(block)?;
        let end = self.blocks.get(block + 1).copied().unwrap_or(self.lines);
        Some(start..end.max(start + 1))
    }

    /// The line of the heading a link such as `#next-steps` points to.
    pub fn heading(&self, fragment: &str) -> Option<usize> {
        let fragment = fragment.to_lowercase();
        let mut headings = self.headings.iter();
        headings
            .find(|heading| heading.slug == fragment)
            .map(|heading| heading.line)
    }
}

/// Reads the text the way the preview does, so that both find the same blocks.
fn parse(text: &str) -> Option<Node> {
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    // The parser panics on some texts (wooorm/markdown-rs#275). Nothing it
    // holds is used after that.
    let read = AssertUnwindSafe(|| markdown::to_mdast(text, &options));
    std::panic::catch_unwind(read).ok()?.ok()
}

fn first_line(node: &Node) -> usize {
    node.position().map_or(0, |place| place.start.line - 1)
}

fn find_headings(node: &Node, slugs: &mut Slugs, headings: &mut Vec<Heading>) {
    if let Node::Heading(_) = node {
        headings.push(Heading {
            slug: slugs.next(&node_text(node)),
            line: first_line(node),
        });
        return;
    }
    for child in node.children().into_iter().flatten() {
        find_headings(child, slugs, headings);
    }
}

fn node_text(node: &Node) -> String {
    match node {
        Node::Text(text) => text.value.clone(),
        Node::InlineCode(code) => code.value.clone(),
        Node::InlineMath(math) => math.value.clone(),
        _ => {
            let children = node.children().into_iter().flatten();
            children.map(node_text).collect()
        }
    }
}

/// The names of headings in links, as GitHub makes them.
#[derive(Default)]
struct Slugs(HashMap<String, usize>);

impl Slugs {
    fn next(&mut self, title: &str) -> String {
        let kept = title.trim().chars().filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c => c.is_alphanumeric().then_some(c),
        });
        let slug = kept.collect::<String>().to_lowercase();
        let count = self.0.entry(slug.clone()).or_default();
        let ix = *count;
        *count += 1;
        match ix {
            0 => slug,
            ix => format!("{slug}-{ix}"),
        }
    }
}

/// The box of a task.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskBox {
    /// The character between the brackets, as bytes of the line.
    pub mark: Range<usize>,
    pub checked: bool,
}

impl TaskBox {
    /// What to put in place of the mark to change it.
    pub fn toggled(&self) -> &'static str {
        if self.checked { " " } else { "x" }
    }
}

/// The task on a line, given the text's lines. A line in a code block that
/// looks like a task is none.
pub fn task_on_line<L: AsRef<str>>(lines: impl Iterator<Item = L>, at: usize) -> Option<TaskBox> {
    let mut fence: Option<Fence> = None;
    for (ix, line) in lines.enumerate() {
        let line = line.as_ref();
        if ix == at {
            return match fence {
                Some(_) => None,
                None => task_box(line),
            };
        }
        let content = &line[content_start(line)..];
        match &fence {
            Some(open) if open.is_closed_by(line) => fence = None,
            Some(_) => {}
            None => fence = Fence::opened_by(content),
        }
    }
    None
}

struct Fence {
    mark: char,
    length: usize,
}

impl Fence {
    fn opened_by(content: &str) -> Option<Self> {
        let mark = content.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let rest = content.trim_start_matches(mark);
        let length = content.len() - rest.len();
        // ```` ```code``` ```` on one line is a code span.
        (length >= 3 && !(mark == '`' && rest.contains('`'))).then_some(Self { mark, length })
    }

    fn is_closed_by(&self, line: &str) -> bool {
        let line = line.trim_start_matches([' ', '\t', '>']).trim_end();
        line.len() >= self.length && line.chars().all(|c| c == self.mark)
    }
}

/// Where a line's own text starts, after quote and list marks.
fn content_start(line: &str) -> usize {
    let mut at = 0;
    loop {
        at += spaces(&line[at..]);
        let rest = &line[at..];
        if rest.starts_with('>') {
            at += 1;
        } else if let Some(length) = list_mark(rest) {
            at += length;
        } else {
            return at;
        }
    }
}

fn spaces(text: &str) -> usize {
    text.len() - text.trim_start_matches([' ', '\t']).len()
}

/// The length of a mark such as `-` or `12.` that a space follows.
fn list_mark(text: &str) -> Option<usize> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let mark = text[digits..].chars().next()?;
    let is_mark = match digits {
        0 => matches!(mark, '-' | '*' | '+'),
        1..=9 => matches!(mark, '.' | ')'),
        _ => false,
    };
    let length = digits + 1;
    (is_mark && text[length..].starts_with([' ', '\t'])).then_some(length)
}

fn task_box(line: &str) -> Option<TaskBox> {
    let start = content_start(line);
    // There is a list mark right before the box.
    let before = line[..start].trim_end();
    if !before.ends_with(['-', '*', '+', '.', ')']) {
        return None;
    }
    let rest = line[start..].strip_prefix('[')?;
    let mark = rest.chars().next()?;
    let checked = match mark {
        ' ' | '\t' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    let after = rest[1..].strip_prefix(']')?;
    let has_text = after.starts_with([' ', '\t']) && !after.trim().is_empty();
    has_text.then_some(TaskBox {
        mark: start + 1..start + 2,
        checked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\
---
title: Plan
---

# Plan

First
paragraph.

- one
- two

```rust
# not a heading
```

## Next *steps*

## Next steps
";

    #[test]
    fn blocks_start_where_the_source_says() {
        let outline = Outline::of(TEXT);
        assert_eq!(outline.blocks, [0, 4, 6, 9, 12, 16, 18]);
        assert_eq!(outline.len(), 7);
    }

    #[test]
    fn a_line_has_a_place_and_a_place_a_line() {
        let outline = Outline::of(TEXT);
        assert_eq!(outline.place(0.), Some((0, 0.)));
        // The second of the three lines of the paragraph, the empty one
        // counted.
        assert_eq!(outline.place(7.5), Some((2, 0.5)));
        for line in [0., 3.25, 6., 10.5, 18.] {
            let (block, part) = outline.place(line).unwrap();
            assert!((outline.line(block, part) - line).abs() < 1e-9, "{line}");
        }
        assert_eq!(outline.place(500.), Some((6, 1.)));
        assert_eq!(Outline::of("").place(0.), None);
        // Before the first block.
        assert_eq!(Outline::of("\n\nlate").place(0.), Some((0, 0.)));
    }

    #[test]
    fn footnotes_are_not_among_the_blocks() {
        let outline = Outline::of("one[^1]\n\n[^1]: note\n\ntwo\n");
        assert_eq!(outline.blocks, [0, 4]);
    }

    #[test]
    fn headings_are_found_by_their_links() {
        let outline = Outline::of(TEXT);
        assert_eq!(outline.heading("plan"), Some(4));
        assert_eq!(outline.heading("next-steps"), Some(16));
        assert_eq!(outline.heading("Next-Steps-1"), Some(18));
        assert_eq!(outline.heading("not-a-heading"), None);
        let other = Outline::of("> # 使い方：`run`, 1.0!\n\nSet\nup\n===\n");
        assert_eq!(other.heading("使い方run-10"), Some(0));
        assert_eq!(other.heading("setup"), Some(2));
        assert_eq!(other.heading("set\nup"), None);
    }

    #[test]
    fn a_text_the_parser_cannot_take_has_no_blocks() {
        // Whatever comes in, there is an answer.
        for text in ["", "\n", "[", "a\u{0}b", "$$\n", "---\n"] {
            let _ = Outline::of(text);
        }
    }

    fn task(text: &str, line: usize) -> Option<(String, bool)> {
        let found = task_on_line(text.lines(), line)?;
        let line = text.lines().nth(line)?;
        Some((line[..found.mark.start].to_owned(), found.checked))
    }

    #[test]
    fn tasks_are_found_on_their_line() {
        let text = "\
- [ ] open
* [x] done
  12) [X] nested
> - [ ] quoted
- - [ ] twice
- [ ]
- [ ]close
- [-] other
[ ] no list
text - [ ] inside
";
        let is = |before: &str, checked| Some((before.to_owned(), checked));
        assert_eq!(task(text, 0), is("- [", false));
        assert_eq!(task(text, 1), is("* [", true));
        assert_eq!(task(text, 2), is("  12) [", true));
        assert_eq!(task(text, 3), is("> - [", false));
        assert_eq!(task(text, 4), is("- - [", false));
        for line in 5..=10 {
            assert_eq!(task(text, line), None, "{line}");
        }
    }

    #[test]
    fn code_has_no_tasks() {
        let text = "\
```sh
- [ ] code
~~~
- [ ] still code
````
- [ ] task
- item
  ~~~
  - [ ] code
  ~~~
  - [ ] task
```one line```
- [ ] task
";
        let tasks: Vec<usize> = (0..13).filter(|ix| task(text, *ix).is_some()).collect();
        assert_eq!(tasks, [5, 10, 12]);
    }

    /// The parser is what the preview goes by.
    #[test]
    fn the_parser_finds_the_same_tasks() {
        fn collect(node: &Node, lines: &mut Vec<(usize, bool)>) {
            if let Node::ListItem(item) = node
                && let Some(checked) = item.checked
            {
                lines.push((first_line(node), checked));
            }
            for child in node.children().into_iter().flatten() {
                collect(child, lines);
            }
        }
        let text = "\
- [ ] a
- [x] b
  - [ ] c

    ```
    - [ ] code
    ```
1. [X] d

> * [ ] e
>
> ~~~
> - [ ] code
> ~~~

- [ ]

text
- [ ] f
";
        let mut parsed = Vec::new();
        collect(&parse(text).unwrap(), &mut parsed);
        let found: Vec<(usize, bool)> = (0..text.lines().count())
            .filter_map(|ix| Some((ix, task_on_line(text.lines(), ix)?.checked)))
            .collect();
        assert_eq!(found, parsed);
    }
}
