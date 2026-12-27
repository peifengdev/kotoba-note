//! Every command: its action, its key and its place in the menu bar.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, Search, SelectAll, Undo};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};
use kotoba_note_core::config::ThemeChoice;
use rust_i18n::t;

actions!(
    kotoba_note,
    [
        About,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
        NewNote,
        CloseTab,
        ReopenTab,
        DeleteNote,
        NextTab,
        PreviousTab,
        ToggleSidebar,
        FocusSidebar,
        NextTheme,
        Minimize,
        Zoom,
        ListUp,
        ListDown,
        ListOpen,
        ListDelete,
        ListLeave,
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

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-n", NewNote, None),
        KeyBinding::new("cmd-w", CloseTab, None),
        KeyBinding::new("cmd-shift-t", ReopenTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        KeyBinding::new("cmd-shift-e", FocusSidebar, None),
        KeyBinding::new("alt-cmd-t", NextTheme, None),
    ]);
    let numbered = [
        "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
    ];
    let numbered = numbered.into_iter().enumerate();
    cx.bind_keys(numbered.map(|(ix, key)| KeyBinding::new(key, SelectTab(ix), None)));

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
}

/// The menu bar, in the interface language and with the chosen theme checked.
/// Set again whenever one of them changes.
pub fn set_menus(theme: ThemeChoice, cx: &mut App) {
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
    cx.set_menus([
        // macOS shows the application's own name for the first menu.
        Menu::new("ことばノート").items([
            MenuItem::action(t!("menu.about"), About),
            MenuItem::separator(),
            MenuItem::os_submenu(t!("menu.services"), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(t!("menu.hide"), Hide),
            MenuItem::action(t!("menu.hide_others"), HideOthers),
            MenuItem::action(t!("menu.show_all"), ShowAll),
            MenuItem::separator(),
            MenuItem::action(t!("menu.quit"), Quit),
        ]),
        Menu::new(t!("menu.file")).items([
            MenuItem::action(t!("menu.new_note"), NewNote),
            MenuItem::separator(),
            MenuItem::action(t!("menu.close_tab"), CloseTab),
            MenuItem::action(t!("menu.reopen_tab"), ReopenTab),
            MenuItem::separator(),
            MenuItem::action(t!("menu.delete_note"), DeleteNote),
        ]),
        Menu::new(t!("menu.edit")).items([
            MenuItem::os_action(t!("menu.undo"), Undo, OsAction::Undo),
            MenuItem::os_action(t!("menu.redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(t!("menu.cut"), Cut, OsAction::Cut),
            MenuItem::os_action(t!("menu.copy"), Copy, OsAction::Copy),
            MenuItem::os_action(t!("menu.paste"), Paste, OsAction::Paste),
            MenuItem::os_action(t!("menu.select_all"), SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action(t!("menu.find"), Search),
        ]),
        Menu::new(t!("menu.view")).items([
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
