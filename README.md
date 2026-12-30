# ことばノート (Kotoba Note)

**English** · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md)

A small, fast note and Markdown editor for macOS. Press ⌘N and type: the note
is kept. Open your folders next to it, and read Markdown as well as you write
it.

Website: [note.kotoba.day](https://note.kotoba.day)

![ことばノート with notes and folders on the left, and a Markdown file as source and preview side by side](docs/images/app-en.webp)

> **[Download the latest version](https://github.com/peifengdev/kotoba-note/releases/latest)**
> for Macs with Apple silicon and macOS 13 or later. Open the disk image and
> drag the app to Applications. You can also [build it](#build) yourself.

## What it does

**Notes without saving**

- ⌘N opens an empty note with the cursor in it. No name, no place, no dialog.
- The first line is the title. The note is kept through quitting, crashes and
  restarts, until you delete it, and then it goes to the Trash.
- When a note becomes something more, ⌘S moves it into a folder as an ordinary
  file. It stays in the list of notes. A file you open or drop on the window
  joins the list too.

**Several folders in one window**

- Add any folders as workspaces. Their files open in one row of tabs, beside
  your notes.
- Go to any note or file by a few letters of its name (⌘P), or search the text
  of all folders (⌘⇧F). Files in `.gitignore` are left out.
- Make, rename and delete files in the tree.

**Markdown to read and to write**

- Edit, Split or Preview. In Split both sides scroll together.
- Click a task box in the preview and the source changes. Links open files in
  tabs, and pictures from your folder are shown.
- Tables, footnotes, front matter, and code in colour.

**Other text files too**

- Code is highlighted for many languages. View shows a file for reading only,
  so that no key changes it by accident.
- Find and replace in the text you are in (⌘F), with every match marked.
- Multiple cursors, column selection, and ⌘D for the next place with the same
  text. With nothing selected, ⌘C and ⌘X take the whole line.

**At home on your Mac**

- Three themes: Light, Dark and ことば, a sakura pink. Auto follows the system.
- English, Japanese, Simplified Chinese and Traditional Chinese.
- Everything can be done from the keyboard, and every control has a name for
  VoiceOver.

| Light | Dark | ことば |
|:---:|:---:|:---:|
| ![The Light theme](docs/images/theme-light.webp) | ![The Dark theme](docs/images/theme-dark.webp) | ![The ことば theme](docs/images/theme-kotoba.webp) |

## The ideas behind it

**Write first, file later.** A thought is gone while you choose a name and a
folder for it. So a note asks for neither. It can be put in order later, or
never.

**Nothing you typed is lost.** Notes are written to disk while you type.
Unsaved edits to files are kept as well, apart from the file: close the tab,
quit or crash, and they are there when you come back.

**Your files are yours.** Notes are plain `.md` files in one folder, which any
other program can read. A file in your folders changes only when you save,
make, rename or delete it. When another program changed it in the meantime,
the app merges both versions, or asks if they touch the same lines. It never
overwrites blindly.

**Ready when it opens.** The window comes up with the last session in it and
the cursor where it was, in about a quarter of a second on an Apple silicon
Mac. Whatever is not needed for that first picture waits.

**Quiet.** No account, no telemetry, no update prompts. The app makes no
network requests at all; a picture on the web is shown as its description.

**Small on purpose.** No plugins, no AI chat, no sync, no terminal. For larger
work, ⌥⌘O hands the file to your code editor. To sync your notes, put their
folder where your sync service looks.

**Made for reading.** Text has a contrast of at least 4.5:1 in every theme, and
a test checks it. Japanese and Chinese are counted in characters, English in
words. The colours come from the ことば apps for learning Japanese, where they
mark the parts of speech; here they mark the parts of code.

## Keys

| Key | Action |
|---|---|
| ⌘N | New note |
| ⌘O | Add a folder, or open a file |
| ⌘P | Go to a note or file |
| ⌘S | Save the file, or move the note into a folder |
| ⌘E · ⌘\ | Edit or Preview · Split |
| ⌘L | Check or uncheck the task on this line |
| ⌘D · ⌃⌘G | Select the next place with the same text · Select all of them |
| ⌘⇧L | Split the selection into lines, with a cursor on each |
| ⌃⇧↑ · ⌃⇧↓ · ⌘-click | Add a cursor above · below · where you click |
| ⌘C · ⌘X | Copy · Cut. With nothing selected, the whole line |
| ⌘F · ⌥⌘F · ⌘⇧F | Find in this text · Find and replace · Search all folders |
| ⌘G · ⌘⇧G | Next match · Previous match, while the find bar is open |
| ⌘W · ⌘⇧T | Close the tab · Open it again |
| ⌘B · ⌘⇧E | Hide or show the sidebar · Go to it |
| ⌥⌘T | Next theme |
| ⌘, | Settings |

⌃F, ⌃C, ⌃X and ⌃V do the same as with ⌘. The other keys are in the menus.

## Build

Needs macOS 13 or later, Xcode's command line tools and
[rustup](https://rustup.rs). It has been tested on Apple silicon only.

```sh
scripts/bundle-macos.sh            # makes target/bundle/ことばノート.app
scripts/bundle-macos.sh --install  # and puts it in /Applications
```

The app is signed for the Mac that built it; another Mac will refuse it.

To run it from the source: `cargo run -p kotoba-note`. Set `KOTOBA_NOTE_DIR`
to a folder of your choice to keep test notes away from your own.

From a shell, the program takes files and folders to open:

```sh
/Applications/ことばノート.app/Contents/MacOS/kotoba-note ~/Projects/site README.md
```

### Where your data is

Everything is in `~/Library/Application Support/kotoba-note/`: the notes, the
unsaved edits, the last session and `config.toml`. The notes can be kept in
another folder; choose it in the settings (⌘,).

## In this repository

It is written in Rust with [GPUI](https://gpui.rs).

- `crates/core`: notes, files, merging and search, without any interface
- `crates/app`: the app
- `locales`: the text of the interface in four languages
- [docs/design/tokens.json](docs/design/tokens.json): the three themes' colours
- [AGENTS.md](AGENTS.md): rules for agents working in this repository

## License

Code: [MIT](LICENSE).

The headings of the preview use Zen Maru Gothic, under the
[SIL Open Font License 1.1](crates/app/fonts/OFL.txt).

The ことば name, app icons, character artwork and wordmarks are not covered
by the MIT license. Forks should use their own name and icon.
