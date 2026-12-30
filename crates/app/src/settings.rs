//! ⌘,: the settings. Each one works as soon as it is changed, and is kept in
//! `config.toml`.

use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{InputEvent, InputState, NumberInput};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, PathPromptOptions, Role as Accessible, SharedString, Subscription,
    WeakEntity, Window, div, px,
};
use kotoba_note_core::config::{self, Config, FONT_SIZES, ThemeChoice};
use kotoba_note_core::{Item, Result, short_path};
use rust_i18n::t;

use crate::commands::{set_menus, theme_name};
use crate::documents::{notify, notify_failure};
use crate::language::{self, LANGUAGES};
use crate::theme::{self, Role, color};
use crate::view::AppView;

type Fonts = SearchableVec<SharedString>;

pub struct SettingsPanel {
    app: WeakEntity<AppView>,
    /// As it is in the file.
    config: Config,
    config_path: PathBuf,
    fonts: Entity<SelectState<Fonts>>,
    size: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl SettingsPanel {
    fn new(
        app: WeakEntity<AppView>,
        config_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let font = theme::editor_font();
        let fonts = cx.new(|cx| {
            let known = SearchableVec::new(vec![font.family.clone()]);
            let mut fonts = SelectState::new(known, None, window, cx).searchable(true);
            fonts.set_selected_value(&font.family, window, cx);
            fonts
        });
        let size = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(font.size.to_string())
                .step(0.5)
                .min(FONT_SIZES.0.into())
                .max(FONT_SIZES.1.into())
        });
        let subscriptions = [
            cx.subscribe_in(
                &fonts,
                window,
                |this, _, event: &SelectEvent<Fonts>, window, cx| {
                    if let SelectEvent::Confirm(Some(family)) = event {
                        let saved = config::save_editor_font(&this.config_path, Some(family));
                        let size = theme::editor_font().size;
                        this.set_font(family.clone(), size, saved, window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &size,
                window,
                |this, size, event: &InputEvent, window, cx| {
                    // On the way to a number, "1" is not a size yet.
                    let range = FONT_SIZES.0..=FONT_SIZES.1;
                    let typed = size.read(cx).value().trim().parse().ok();
                    let typed = typed.filter(|size| range.contains(size));
                    if let (InputEvent::Change, Some(size)) = (event, typed) {
                        let saved = config::save_editor_font_size(&this.config_path, size);
                        let family = theme::editor_font().family;
                        this.set_font(family, size, saved, window, cx);
                    }
                },
            ),
        ];

        // Looking through the installed fonts takes a while.
        let text_system = cx.text_system().clone();
        cx.spawn_in(window, async move |this, cx| {
            let names = cx
                .background_spawn(async move {
                    let mut names = text_system.all_font_names();
                    // Those with a dot are the system's own.
                    names.retain(|name| !name.starts_with('.'));
                    names.sort_by_key(|name| name.to_lowercase());
                    names.dedup();
                    names
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.fonts.update(cx, |fonts, cx| {
                    let names = names.into_iter().map(SharedString::from);
                    fonts.set_items(SearchableVec::new(names.collect::<Vec<_>>()), window, cx);
                    fonts.set_selected_value(&theme::editor_font().family, window, cx);
                });
            });
        })
        .detach();

        Self {
            app,
            config: Config::load(&config_path),
            config_path,
            fonts,
            size,
            _subscriptions: subscriptions,
        }
    }

    /// Reads the file again after a change.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.config = Config::load(&self.config_path);
        cx.notify();
    }

    fn in_app(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut AppView, &mut Window, &mut Context<AppView>),
    ) {
        let _ = self.app.update(cx, |app, cx| act(app, window, cx));
        self.refresh(cx);
    }

    fn set_font(
        &mut self,
        family: SharedString,
        size: f32,
        saved: Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.in_app(window, cx, |app, window, cx| {
            app.set_editor_font(&family, size, cx);
            app.report_unsaved_setting(saved, window, cx);
        });
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.app.read_with(cx, |app, _| app.theme);
        let theme = theme.unwrap_or(self.config.theme);
        let themes = RadioGroup::horizontal("theme")
            .children(
                ThemeChoice::ALL.map(|theme| Radio::new(theme.key()).label(theme_name(theme))),
            )
            .selected_index(ThemeChoice::ALL.iter().position(|one| *one == theme))
            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                this.in_app(window, cx, |app, window, cx| {
                    app.set_theme(ThemeChoice::ALL[*ix], window, cx)
                })
            }));

        let chosen = self.config.language.as_deref();
        let system = Radio::new("system").label(t!("settings.system").into_owned());
        let names =
            LANGUAGES.map(|one| Radio::new(one).label(t!(format!("language.{one}")).into_owned()));
        let languages = RadioGroup::horizontal("language")
            .child(system)
            .children(names)
            .selected_index(match chosen {
                None => Some(0),
                Some(chosen) => LANGUAGES
                    .iter()
                    .position(|one| *one == chosen)
                    .map(|ix| ix + 1),
            })
            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                let language = ix.checked_sub(1).map(|ix| LANGUAGES[ix]);
                this.in_app(window, cx, |app, window, cx| {
                    app.set_language(language, window, cx)
                });
            }));

        let data_folder = self.config_path.parent().unwrap_or(Path::new("/"));
        let folder = short_path(&self.config.notes_folder(data_folder));
        let folder = v_flex()
            .gap(px(8.))
            .child(folder)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(color(Role::TextSecondary))
                    .child(t!("settings.folder_hint").into_owned()),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        Button::new("change-folder")
                            .outline()
                            .small()
                            .label(t!("settings.change"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.in_app(window, cx, |app, window, cx| {
                                    app.ask_for_notes_folder(window, cx)
                                })
                            })),
                    )
                    .when(self.config.notes_folder.is_some(), |row| {
                        row.child(
                            Button::new("default-folder")
                                .ghost()
                                .small()
                                .label(t!("settings.default"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.in_app(window, cx, |app, window, cx| {
                                        app.offer_notes_folder(None, window, cx)
                                    })
                                })),
                        )
                    }),
            );

        let font = h_flex()
            .gap(px(10.))
            .child(
                div().w(px(230.)).child(
                    Select::new(&self.fonts)
                        .accessibility_label(t!("settings.font"))
                        .search_placeholder(t!("settings.search_font")),
                ),
            )
            .child(
                div()
                    .w(px(130.))
                    .child(NumberInput::new(&self.size).accessibility_label(t!("settings.size"))),
            );

        v_flex()
            .id("settings")
            .gap(px(20.))
            .py(px(6.))
            .child(row(t!("settings.theme").into_owned(), 20., themes))
            .child(row(t!("settings.language").into_owned(), 20., languages))
            .child(row(t!("settings.folder").into_owned(), 18., folder))
            .child(row(t!("settings.font").into_owned(), 32., font))
    }
}

/// A setting with its name, which is in the middle of the first `height` of
/// the control.
fn row(name: impl Into<SharedString>, height: f32, control: impl IntoElement) -> impl IntoElement {
    let name = name.into();
    h_flex()
        .id(name.clone())
        .role(Accessible::Group)
        .aria_label(name.clone())
        .items_start()
        .gap(px(16.))
        .child(
            h_flex()
                .flex_none()
                .w(px(140.))
                .h(px(height))
                .text_color(color(Role::TextSecondary))
                .child(name),
        )
        .child(div().flex_1().min_w_0().child(control))
}

impl AppView {
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let (app, path) = (cx.weak_entity(), self.config_path.clone());
        let panel = cx.new(|cx| SettingsPanel::new(app, path, window, cx));
        self.settings = panel.downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .w(px(620.))
                .title(t!("settings.title").into_owned())
                .child(panel.clone())
        });
    }

    /// The setting works; it only is not there the next time.
    pub fn report_unsaved_setting(
        &self,
        saved: Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = saved {
            notify_failure("settings.not_kept", &error, window, cx);
        }
    }

    pub fn set_language(
        &mut self,
        language: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        language::apply(language);
        self.language = language.map(str::to_owned);
        set_menus(self.theme, self.menu_for, cx);
        self.name_find_fields(window, cx);
        for tab in &self.tabs {
            if let (Item::Note(_), Some(editor)) = (&tab.item, tab.editor()) {
                let text = t!("note.placeholder").into_owned();
                editor.update(cx, |editor, cx| editor.set_placeholder(text, window, cx));
            }
        }
        let saved = config::save_language(&self.config_path, language);
        self.report_unsaved_setting(saved, window, cx);
        cx.refresh_windows();
    }

    /// Every text stays at the line it is scrolled to.
    fn set_editor_font(&mut self, family: &str, size: f32, cx: &mut Context<Self>) {
        let before = theme::line_height();
        theme::set_editor_font(Some(family), Some(size));
        theme::apply(self.theme, cx);
        let ratio = f64::from(theme::line_height()) / f64::from(before);
        for tab in &mut self.tabs {
            tab.position.scroll *= ratio;
            let scroll = tab.position.scroll;
            if let Some(editor) = tab.editor() {
                editor.update(cx, |editor, cx| editor.set_scroll_y_f64(scroll, cx));
            }
        }
        cx.notify();
    }

    // The notes folder

    fn ask_for_notes_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("settings.choose").into_owned().into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await {
                let folder = paths.into_iter().next();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.offer_notes_folder(folder, window, cx)
                });
            }
        })
        .detach();
    }

    /// Changes the notes folder, after asking what to do with the notes there
    /// are. `None` is the folder the app starts with.
    fn offer_notes_folder(
        &mut self,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.list.as_ref().map_or(0, Vec::len);
        if count == 0 {
            self.change_notes_folder(folder, true, cx);
            return;
        }
        let shown = short_path(&self.notes_folder(folder.as_deref()));
        let app = cx.weak_entity();
        let default = cx.focus_handle();
        window.open_dialog(cx, {
            let default = default.clone();
            move |dialog, _, _| {
                let answer = |bring: bool| {
                    let (app, folder) = (app.clone(), folder.clone());
                    move |window: &mut Window, cx: &mut App| {
                        window.close_dialog(cx);
                        let folder = folder.clone();
                        let _ =
                            app.update(cx, |app, cx| app.change_notes_folder(folder, bring, cx));
                    }
                };
                let (leave, bring) = (answer(false), answer(true));
                let detail = t!("settings.move_detail", folder = shown, count = count);
                dialog
                    .w(px(460.))
                    .title(t!("settings.move_title").into_owned())
                    .child(v_flex().gap(px(8.)).children(detail.lines().map(|line| {
                        let line = SharedString::from(line.to_owned());
                        div()
                            .id(line.clone())
                            .role(Accessible::Label)
                            .aria_label(line.clone())
                            .child(line)
                    })))
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("cancel")
                                    .outline()
                                    .label(t!("delete.cancel"))
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("leave")
                                    .outline()
                                    .label(t!("settings.leave"))
                                    .on_click(move |_, window, cx| leave(window, cx)),
                            )
                            .child(
                                Button::new("bring")
                                    .primary()
                                    .track_focus(&default)
                                    .label(t!("settings.bring"))
                                    .on_click(move |_, window, cx| bring(window, cx)),
                            ),
                    )
            }
        });
        // Return moves them. The dialog has the focus until it is drawn.
        window.defer(cx, move |window, cx| default.focus(window, cx));
    }

    fn notes_folder(&self, folder: Option<&Path>) -> PathBuf {
        let config = Config {
            notes_folder: folder.map(Path::to_path_buf),
            ..Default::default()
        };
        config.notes_folder(self.config_path.parent().unwrap_or(Path::new("/")))
    }

    fn change_notes_folder(
        &mut self,
        folder: Option<PathBuf>,
        bring: bool,
        cx: &mut Context<Self>,
    ) {
        let to = self.notes_folder(folder.as_deref());
        let path = self.config_path.clone();
        self.autosave.change_folder(to, bring, move || {
            config::save_notes_folder(&path, folder.as_deref())
        });
        cx.notify();
    }

    /// The notes are in the new folder, or were left in the old one: then
    /// their tabs close.
    pub fn notes_folder_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(ix) = self.tabs.iter().position(|tab| {
            let id = tab.item.note();
            !tab.empty && id.is_some_and(|id| !self.notes.path(id).exists())
        }) {
            self.remove_tab(ix, window, cx);
        }
        self.session_changed();
        if let Some(panel) = self.settings.upgrade() {
            panel.update(cx, |panel, cx| panel.refresh(cx));
        }
        let config = Config::load(&self.config_path);
        let folder = short_path(&self.notes_folder(config.notes_folder.as_deref()));
        let message = t!("settings.folder_changed", folder = folder).into_owned();
        notify(message, window, cx);
    }
}
