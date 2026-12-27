# ことばノート (Kotoba Note)

A small, fast note and Markdown editor for macOS, from the ことば family of
apps.

> **Status: early.** Quick notes, folders and files work. The Markdown
> preview and search in files are not built yet. There is no download; build it as below.

## What it is for

- **Several folders in one window.** Add any folders as workspaces and keep
  their files in tabs side by side.
- **Notes without saving.** Press ⌘N and type. The note is kept, through
  quitting, crashes and restarts, until you delete it.
- **Ready when it opens.** The last session comes back with the cursor where
  it was.
- **Markdown to read and to write.** Source, rendered preview, or both.
- **Quiet.** No update prompts and no network requests.

Three themes from the ことば apps: Light, Dark and ことば.
English, Japanese and Traditional Chinese.

## Build

Needs macOS, Xcode's command line tools and [rustup](https://rustup.rs).

```sh
scripts/bundle-macos.sh            # makes target/bundle/ことばノート.app
scripts/bundle-macos.sh --install  # and puts it in /Applications
```

To run it from the source: `cargo run -p kotoba-note`. Set `KOTOBA_NOTE_DIR`
to a folder of your choice to keep test notes away from your own.

From a shell, the program takes files and folders to open:

```sh
/Applications/ことばノート.app/Contents/MacOS/kotoba-note ~/Projects/site README.md
```

## Documents

- [docs/design/tokens.json](docs/design/tokens.json): the three themes' colours
- [AGENTS.md](AGENTS.md): rules for agents working in this repository

## License

Code: [MIT](LICENSE).

The ことば name, app icons, character artwork and wordmarks are not covered
by the MIT license. Forks should use their own name and icon.
