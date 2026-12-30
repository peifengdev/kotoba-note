//! kotoba-note: a small note and Markdown editor for macOS.

mod commands;
mod documents;
mod editing;
mod find;
mod go_to;
mod icons;
mod language;
mod markdown;
mod notes_list;
mod opening;
mod preview;
mod search;
mod settings;
mod sidebar;
mod status;
mod syntax;
mod tab;
mod tabs;
mod theme;
mod tree;
mod tree_view;
mod view;
mod workspaces;

#[cfg(test)]
mod tests;

use std::process::ExitCode;

use gpui_kit::component::TitleBar;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, DisplayId, TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};
use kotoba_note_core::config::{self, Config};
use kotoba_note_core::session::{self, Frame, Session};

use opening::Start;
use view::AppView;

rust_i18n::i18n!("../../locales", fallback = "en");

/// The top row of the sidebar and the tab strip. The traffic lights are in it.
const TOP_ROW: f32 = 44.;
const TRAFFIC_LIGHTS: f32 = 16.;

/// Where the window was, or the middle of the main screen when that screen or
/// that place is gone.
fn window_place(frame: Option<&Frame>, cx: &App) -> (Option<DisplayId>, Bounds<gpui_kit::Pixels>) {
    let kept = frame.and_then(|frame| {
        let display = cx.displays().into_iter().find(|display| {
            let name = display.uuid().ok().map(|uuid| uuid.to_string());
            name.is_some() && name == frame.display
        })?;
        let bounds = Bounds::new(
            point(px(frame.x), px(frame.y)),
            size(px(frame.width), px(frame.height)),
        );
        // The title bar must be where the mouse can reach it.
        let screen = display.bounds().size;
        let handle = bounds.origin + point(px(TOP_ROW), px(TOP_ROW / 2.));
        let reachable = handle.x > px(0.)
            && handle.y > px(0.)
            && handle.x < screen.width
            && handle.y < screen.height;
        reachable.then(|| (Some(display.id()), bounds))
    });
    kept.unwrap_or_else(|| {
        let default = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        (None, default)
    })
}

fn main() -> ExitCode {
    let arguments = match opening::start() {
        Start::Window(paths) => paths,
        Start::Exit(code) => return code,
    };
    // macOS may ask before there is a window; the requests wait for it.
    let (sender, requests) = async_channel::unbounded();
    if !arguments.is_empty() {
        let _ = sender.try_send(arguments);
    }
    let application = gpui_kit::application().with_assets(icons::AppAssets);
    application.on_open_urls(move |urls| {
        let _ = sender.try_send(opening::paths(urls));
    });
    application.run(|cx| {
        let data_folder = kotoba_note_core::data_folder();
        let config = Config::load(&config::path(&data_folder));
        let session = Session::load(&session::path(&data_folder));

        gpui_kit::init(cx);
        language::apply(config.language.as_deref());
        theme::set_editor_font(config.editor_font.as_deref(), config.editor_font_size);
        markdown::extend_highlighting();
        theme::apply(config.theme, cx);
        commands::bind_keys(cx);
        commands::handle_application_commands(cx);
        commands::set_menus(config.theme, tab::Kind::Note, cx);

        let (display_id, bounds) = window_place(session.window.as_ref(), cx);
        let options = WindowOptions {
            display_id,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some("ことばノート".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px((TOP_ROW - TRAFFIC_LIGHTS) / 2.))),
            }),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| AppView::new(data_folder, config, session, requests, window, cx))
        })
        .detach_and_log_err(cx);

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
    ExitCode::SUCCESS
}
