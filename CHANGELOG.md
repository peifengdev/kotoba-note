# Changelog

## 1.1.0 (2026-12-30)

### Added

- **A new bar to find and replace in the text you are in.** ⌘F opens it above
  the text, and ⌥⌘F goes straight to the replacement. It counts the matches,
  goes from one to the next (↵, ⇧↵, or ⌘G and ⌘⇧G), and can match case and
  whole words. Replacing all is one step to undo.
- **More ways to edit in several places**, with the keys of Sublime Text: ⌘⇧L
  splits the selection into lines, ⌃⌘G selects every place with the same text,
  ⌃⇧↑ and ⌃⇧↓ add a cursor above or below, and ⌘-click adds one where you
  click.
- **Whole lines without selecting them.** With nothing selected, ⌘C and ⌘X
  copy and cut the line the cursor is on, and ⌘V puts it above the current
  line.
- ⌃F, ⌃C, ⌃X and ⌃V work like the same keys with ⌘. In the text, ⌃F and ⌃V no
  longer move the cursor forward or down a page.

### Changed

- Matches, the current match and selected text stand out clearly in all three
  themes. Before, matches were so pale that they were hard to see.
- The colours of code are stronger, so that code stays readable when it is
  selected.
- The selected row in menus and in the ⌘P and ⌘⇧F panels is easier to see.

### Fixed

- ⌘X with nothing selected no longer empties the clipboard.

## 1.0.0 (2026-12-27)

The first release: notes that save themselves, folders as workspaces, Markdown
with a preview, search in all folders, and three themes, in English, Japanese,
Simplified Chinese and Traditional Chinese.
