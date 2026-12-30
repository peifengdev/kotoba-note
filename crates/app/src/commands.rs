//! Every command: its action, its key and its place in the menu bar.

use gpui_kit::base::input::{AddCursorAbove, AddCursorBelow};
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, Search, SelectAll, Undo};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};
use kotoba_note_core::config::ThemeChoice;
use rust_i18n::t;

use crate::tab::Kind;

actions!(
    kotoba_note,
    [
        About,
        Settings,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        NewNote,
        Open,
        GoTo,
        SearchWorkspaces,
        SelectNextOccurrence,
        Save,
        SaveMine,
        UseDisk,
        Rename,
        MoveToTrash,
        Reveal,
        KeepInNotes,
        CopyPath,
        OpenElsewhere,
        CloseTab,
        ReopenTab,
        DeleteNote,
        NextTab,
        PreviousTab,
        ToggleSidebar,
        FocusSidebar,
        NextTheme,
        TogglePreview,
        ToggleSplit,
        ToggleTask,
        PreviewUp,
        PreviewDown,
        PreviewPageUp,
        PreviewPageDown,
        PreviewStart,
        PreviewEnd,
        Minimize,
        Zoom,
        ListUp,
        ListDown,
        ListOpen,
        ListDelete,
        ListLeave,
        TreeUp,
        TreeDown,
        TreeActivate,
        TreeExpand,
        TreeCollapse,
        TreeShowIgnored,
        TreeNewFile,
        TreeNewFolder,
        TreeMoveUp,
        TreeMoveDown,
        GoToClose,
        GoToNewNote,
        SearchClose,
        SearchCase,
        SearchPattern,
        SearchHere,
        SelectAllOccurrences,
        SplitIntoLines,
        FindAndReplace,
        FindNext,
        FindPrevious,
        FindConfirm,
        FindOtherField,
        FindCase,
        FindWord,
        FindClose,
        ReplaceAll,
    ]
);

/// Selects a tab by its position, counting from 0.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = kotoba_note, no_json)]
pub struct SelectTab(pub usize);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = kotoba_note, no_json)]
pub struct SetTheme(pub ThemeChoice);

/// The key context of the Notes list.
pub const LIST_CONTEXT: &str = "NotesList";
/// The key context of the file tree.
pub const TREE_CONTEXT: &str = "FileTree";
/// The key context of the preview.
pub const PREVIEW_CONTEXT: &str = "Preview";
/// The key context of the panel of ⌘P.
pub const GO_TO_CONTEXT: &str = "GoTo";
/// The key context of the panel of ⌘⇧F.
pub const SEARCH_CONTEXT: &str = "SearchWorkspaces";
/// The key context of the bar of ⌘F.
pub const FIND_CONTEXT: &str = "Find";
/// The key context of the text of a tab.
pub const TEXT_CONTEXT: &str = "Text";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-,", Settings, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-n", NewNote, None),
        KeyBinding::new("cmd-o", Open, None),
        KeyBinding::new("cmd-p", GoTo, None),
        KeyBinding::new("cmd-shift-f", SearchWorkspaces, None),
        // The editor would replace text with it.
        KeyBinding::new("cmd-shift-f", SearchWorkspaces, Some("Input")),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("alt-cmd-s", SaveMine, None),
        KeyBinding::new("alt-cmd-u", UseDisk, None),
        KeyBinding::new("alt-cmd-r", Reveal, None),
        KeyBinding::new("alt-cmd-c", CopyPath, None),
        KeyBinding::new("alt-cmd-o", OpenElsewhere, None),
        KeyBinding::new("alt-cmd-n", KeepInNotes, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-t", ReopenTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-e", FocusSidebar, None),
        KeyBinding::new("alt-cmd-t", NextTheme, None),
        KeyBinding::new("cmd-e", TogglePreview, None),
        KeyBinding::new("cmd-\\", ToggleSplit, None),
        KeyBinding::new("cmd-l", ToggleTask, None),
        KeyBinding::new("cmd-d", SelectNextOccurrence, None),
        KeyBinding::new("ctrl-cmd-g", SelectAllOccurrences, None),
        KeyBinding::new("cmd-shift-l", SplitIntoLines, None),
        KeyBinding::new("alt-cmd-f", FindAndReplace, None),
        KeyBinding::new("cmd-g", FindNext, None),
        KeyBinding::new("cmd-shift-g", FindPrevious, None),
    ]);
    let numbered = [
        "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
    ];
    let numbered = numbered.into_iter().enumerate();
    cx.bind_keys(numbered.map(|(ix, key)| KeyBinding::new(key, SelectTab(ix), None)));

    // For hands that are used to Control. The library has these on ⌘ only.
    let field = Some("Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-c", Copy, field),
        KeyBinding::new("ctrl-x", Cut, field),
        KeyBinding::new("ctrl-v", Paste, field),
    ]);
    let text = Some("Text > Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-f", Search, text),
        KeyBinding::new("ctrl-shift-up", AddCursorAbove, text),
        KeyBinding::new("ctrl-shift-down", AddCursorBelow, text),
    ]);

    let find = Some("Find > Input");
    cx.bind_keys([
        KeyBinding::new("escape", FindClose, find),
        KeyBinding::new("enter", FindConfirm, find),
        KeyBinding::new("shift-enter", FindPrevious, find),
        KeyBinding::new("tab", FindOtherField, find),
        KeyBinding::new("shift-tab", FindOtherField, find),
        KeyBinding::new("alt-cmd-c", FindCase, find),
        KeyBinding::new("alt-cmd-w", FindWord, find),
        KeyBinding::new("alt-cmd-enter", ReplaceAll, find),
        KeyBinding::new("ctrl-f", Search, find),
    ]);

    let list = Some(LIST_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", ListUp, list),
        KeyBinding::new("k", ListUp, list),
        KeyBinding::new("down", ListDown, list),
        KeyBinding::new("j", ListDown, list),
        KeyBinding::new("enter", ListOpen, list),
        KeyBinding::new("cmd-backspace", ListDelete, list),
        KeyBinding::new("escape", ListLeave, list),
    ]);

    let tree = Some(TREE_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", TreeUp, tree),
        KeyBinding::new("k", TreeUp, tree),
        KeyBinding::new("down", TreeDown, tree),
        KeyBinding::new("j", TreeDown, tree),
        KeyBinding::new("enter", TreeActivate, tree),
        KeyBinding::new("right", TreeExpand, tree),
        KeyBinding::new("left", TreeCollapse, tree),
        KeyBinding::new("i", TreeShowIgnored, tree),
        KeyBinding::new("n", TreeNewFile, tree),
        KeyBinding::new("shift-n", TreeNewFolder, tree),
        KeyBinding::new("r", Rename, tree),
        KeyBinding::new("cmd-backspace", MoveToTrash, tree),
        KeyBinding::new("alt-up", TreeMoveUp, tree),
        KeyBinding::new("alt-down", TreeMoveDown, tree),
        KeyBinding::new("escape", ListLeave, tree),
    ]);

    let preview = Some(PREVIEW_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", PreviewUp, preview),
        KeyBinding::new("k", PreviewUp, preview),
        KeyBinding::new("down", PreviewDown, preview),
        KeyBinding::new("j", PreviewDown, preview),
        KeyBinding::new("pageup", PreviewPageUp, preview),
        KeyBinding::new("shift-space", PreviewPageUp, preview),
        KeyBinding::new("pagedown", PreviewPageDown, preview),
        KeyBinding::new("space", PreviewPageDown, preview),
        KeyBinding::new("home", PreviewStart, preview),
        KeyBinding::new("cmd-up", PreviewStart, preview),
        KeyBinding::new("end", PreviewEnd, preview),
        KeyBinding::new("cmd-down", PreviewEnd, preview),
        // The library has these for the editor only.
        KeyBinding::new("cmd-z", Undo, preview),
        KeyBinding::new("cmd-shift-z", Redo, preview),
    ]);

    // Before the field's own meaning of these keys.
    let go_to = Some("GoTo > Command > Input");
    cx.bind_keys([
        KeyBinding::new("escape", GoToClose, go_to),
        KeyBinding::new("cmd-enter", GoToNewNote, go_to),
    ]);

    let search = Some("SearchWorkspaces > Command > Input");
    cx.bind_keys([
        KeyBinding::new("escape", SearchClose, search),
        KeyBinding::new("alt-cmd-c", SearchCase, search),
        KeyBinding::new("alt-cmd-r", SearchPattern, search),
        KeyBinding::new("alt-cmd-w", SearchHere, search),
    ]);
}

/// The menu bar, in the interface language, with the chosen theme checked and
/// the commands for what is in the tab. Set again whenever one of them
/// changes.
pub fn set_menus(theme: ThemeChoice, in_tab: Kind, cx: &mut App) {
    let item = |name: String, action: Box<dyn Action>| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled: false,
    };
    let themes = ThemeChoice::ALL.map(|choice| {
        item(theme_name(choice), Box::new(SetTheme(choice))).checked(choice == theme)
    });
    // A text without a preview is edited or only read.
    let toggle_preview = match in_tab {
        Kind::Text => t!("menu.toggle_view"),
        Kind::Note | Kind::Markdown => t!("menu.toggle_preview"),
    };
    cx.set_menus([
        // macOS shows the application's own name for the first menu.
        Menu::new("ことばノート").items([
            MenuItem::action(t!("menu.about"), About),
            MenuItem::separator(),
            MenuItem::action(t!("menu.settings"), Settings),
            MenuItem::separator(),
            MenuItem::os_submenu(t!("menu.services"), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(t!("menu.hide"), Hide),
            MenuItem::action(t!("menu.hide_others"), HideOthers),
            MenuItem::action(t!("menu.show_all"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(t!("menu.quit"), Quit),
        ]),
        Menu::new(t!("menu.file")).items(file_menu(in_tab != Kind::Note)),
        Menu::new(t!("menu.edit")).items([
            MenuItem::os_action(t!("menu.undo"), Undo, OsAction::Undo),
            MenuItem::os_action(t!("menu.redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(t!("menu.cut"), Cut, OsAction::Cut),
            MenuItem::os_action(t!("menu.copy"), Copy, OsAction::Copy),
            MenuItem::os_action(t!("menu.paste"), Paste, OsAction::Paste),
            MenuItem::os_action(t!("menu.select_all"), SelectAll, OsAction::SelectAll),
            MenuItem::action(t!("menu.select_next"), SelectNextOccurrence),
            MenuItem::action(t!("menu.select_occurrences"), SelectAllOccurrences),
            MenuItem::action(t!("menu.split_lines"), SplitIntoLines),
            MenuItem::separator(),
            MenuItem::action(t!("menu.find"), Search),
            MenuItem::action(t!("menu.find_replace"), FindAndReplace),
            MenuItem::action(t!("menu.find_next"), FindNext),
            MenuItem::action(t!("menu.find_previous"), FindPrevious),
            MenuItem::action(t!("menu.search"), SearchWorkspaces),
            MenuItem::separator(),
            MenuItem::action(t!("menu.toggle_task"), ToggleTask),
        ]),
        Menu::new(t!("menu.view")).items([
            MenuItem::action(toggle_preview, TogglePreview),
            MenuItem::action(t!("menu.toggle_split"), ToggleSplit),
            MenuItem::separator(),
            MenuItem::action(t!("menu.toggle_sidebar"), ToggleSidebar),
            MenuItem::action(t!("menu.focus_sidebar"), FocusSidebar),
            MenuItem::separator(),
            MenuItem::submenu(Menu::new(t!("theme.label")).items(themes)),
            MenuItem::action(t!("menu.next_theme"), NextTheme),
        ]),
        Menu::new(t!("menu.window")).items([
            MenuItem::action(t!("menu.minimize"), Minimize),
            MenuItem::action(t!("menu.zoom"), Zoom),
            MenuItem::separator(),
            MenuItem::action(t!("menu.next_tab"), NextTab),
            MenuItem::action(t!("menu.previous_tab"), PreviousTab),
        ]),
    ]);
}

fn file_menu(is_file: bool) -> Vec<MenuItem> {
    let mut items = vec![
        MenuItem::action(t!("menu.new_note"), NewNote),
        MenuItem::action(t!("menu.open"), Open),
        MenuItem::action(t!("menu.go_to"), GoTo),
        MenuItem::separator(),
    ];
    if is_file {
        items.extend([
            MenuItem::action(t!("menu.save"), Save),
            MenuItem::action(t!("menu.save_mine"), SaveMine),
            MenuItem::action(t!("menu.use_disk"), UseDisk),
            MenuItem::separator(),
            MenuItem::action(t!("tree.rename"), Rename),
            MenuItem::action(t!("tree.reveal"), Reveal),
            MenuItem::action(t!("tree.copy_path"), CopyPath),
            MenuItem::action(t!("menu.keep_in_notes"), KeepInNotes),
            MenuItem::action(t!("file.open_elsewhere"), OpenElsewhere),
        ]);
    } else {
        items.push(MenuItem::action(t!("menu.move_note"), Save));
    }
    items.extend([
        MenuItem::separator(),
        MenuItem::action(t!("menu.close_tab"), CloseTab),
        MenuItem::action(t!("menu.reopen_tab"), ReopenTab),
        MenuItem::separator(),
        match is_file {
            true => MenuItem::action(t!("tree.trash"), MoveToTrash),
            false => MenuItem::action(t!("menu.delete_note"), DeleteNote),
        },
    ]);
    items
}

pub fn theme_name(theme: ThemeChoice) -> String {
    match theme {
        ThemeChoice::Auto => t!("theme.auto"),
        ThemeChoice::Light => t!("theme.light"),
        ThemeChoice::Dark => t!("theme.dark"),
        ThemeChoice::Kotoba => t!("theme.kotoba"),
    }
    .into_owned()
}

/// The commands that work without a window.
pub fn handle_application_commands(cx: &mut App) {
    cx.on_action(|_: &About, _| show_about_panel());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// The system's own panel. It shows the bundle's name, icon and version.
#[cfg(target_os = "macos")]
fn show_about_panel() {
    if let Some(main_thread) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(main_thread)
            .orderFrontStandardAboutPanel(None);
    }
}

#[cfg(not(target_os = "macos"))]
fn show_about_panel() {}
