# Rules for agents (kotoba-note)

kotoba-note is a small note and Markdown editor for macOS, written in Rust
with GPUI. It is open source under MIT.

## Read first

`docs/design.md` and `docs/plan.md`, where they are there: the owner's working
notes, which are not in the repository. The first is the source of truth for
behaviour. Work on one milestone of the second at a time, and do not start
the next one unasked.

## Product rules

These hold in every change. If a task conflicts with one, stop and ask.

1. **Never lose text.** Notes and unsaved edits are written to disk while
   the user types, with a temporary file and a rename. The app
   deletes a note only when the user asks, and then it goes to the Trash.
2. **Never write into a workspace unasked.** A file changes only when the
   user saves, creates, renames or deletes it.
3. **Never overwrite blindly.** Saving a file that changed on disk merges or
   asks.
4. **No network.** No update checks, telemetry, or remote fonts and assets.
   Do not add a dependency that makes requests at run time.
5. **Open ready.** Nothing runs synchronously at launch except what the
   first frame needs. The first frame comes within 300 ms, and typing
   takes under 8 ms of CPU per frame.
6. **Colours come from roles.** No colour values in interface code. The
   values are in `docs/design/tokens.json`; the theme module is the only
   place they appear in Rust.
7. **Strings come from locale files.** Every string the user sees exists in
   `en`, `ja`, `zh-CN` and `zh-TW`. Adding a string means adding all four.
8. **Readable and reachable.** Text contrast is at least 4.5:1 in all three
   themes. Every action has a keyboard path and every control has a label
   for VoiceOver.

## Code rules

- `crates/core` has no UI dependency. Everything that touches GPUI is in
  `crates/app`.
- `gpui-kit` stays pinned with `=`. Do not upgrade it as part of other work.
- Before using a GPUI or `gpui-component` API you have not used here, read
  its source in `~/.cargo/registry/src/`. The framework is pre-1.0 and has
  few docs; do not write calls from memory.
- Check the latest stable version of a crate before adding it, and use
  that one.
- New logic in `core` comes with tests. Tests use temporary folders, never
  the real config or notes folder.
- `cargo fmt`, `cargo clippy --workspace -- -D warnings` and
  `cargo test --workspace` pass before you report a task as done.
- Comments and docs are in English. Say what the code is for, not what
  changed.
- The README is in four languages: `README.md`, `README.zh-CN.md`,
  `README.zh-TW.md` and `README.ja.md`. A change to one is made in all four.
- Do not leave dead code, commented-out code, or work-in-progress notes.

## Working rules

- Do not commit, push, tag or publish unless the owner asks.
- Do not install the app over the owner's copy unless asked.
- Where the working notes are there, tick an item in the plan only after
  checking it, and change the design in the same change as the behaviour.
- When you report, say what you ran and what you did not check. A milestone
  that passes tests but was never opened as an app is not checked.
- To look at the running app, use the `driver` feature (debug builds only):
  it drives the window from standard input and saves screenshots.
- Things only a person can check (input methods, trackpad feel, Finder
  integration on a signed build) go in the report as "needs the owner".

## Brand

The ことば name, icons, character art and wordmarks are not covered by the
MIT license and are kept in a separate private library.

- Do not generate, redraw or commit brand artwork.
- The app icon and wordmark are chosen and stay in that library. A build
  without the library uses a plain placeholder icon. New artwork follows the
  library's process and is chosen by the owner.
- Zen Maru Gothic (SIL OFL 1.1) may be bundled, with its license file.
