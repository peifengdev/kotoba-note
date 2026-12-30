//! The three themes. The interface asks for a colour by its role; the values
//! come from `docs/design/tokens.json`, which is compiled in, and appear
//! nowhere else.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui_kit::base::TextViewStyle;
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, FontWeight, HighlightStyle, Hsla, Overflow, Rgba, SharedString, StyleRefinement,
    WindowAppearance, px, relative, rems,
};
use kotoba_note_core::config::ThemeChoice;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// What a colour is for. `docs/design/tokens.json` describes each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Ground,
    Surface,
    SurfaceMuted,
    Hover,
    Selected,
    Border,
    BorderStrong,
    Text,
    TextSecondary,
    TextMuted,
    Accent,
    AccentFill,
    OnAccent,
    AccentSoft,
    Indigo,
    IndigoSoft,
    Selection,
    Notice,
    NoticeSoft,
    MatchGround,
    MatchText,
    MatchCurrentGround,
    MatchCurrentText,
    SyntaxKeyword,
    SyntaxString,
    SyntaxNumber,
    SyntaxComment,
    SyntaxFunction,
    SyntaxType,
}

pub const UI_FONT: &str = ".SystemUIFont";
/// Of code, until the user chooses another one.
const CODE_FONT: &str = "Menlo";
const CODE_SIZE: f32 = 13.5;
/// Between the lines of the editor, for the size of its text.
const LINE_SPACING: f32 = 22. / CODE_SIZE;
/// Of headings in the preview. Registered when the first one opens.
pub const HEADING_FONT: &str = "Zen Maru Gothic";
/// Of the text in the preview.
pub const PREVIEW_SIZE: f32 = 15.;

/// The font of the editor. Its family is also that of code elsewhere.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorFont {
    pub family: SharedString,
    pub size: f32,
}

thread_local! {
    /// Only the main thread draws.
    static EDITOR_FONT: RefCell<EditorFont> = const {
        RefCell::new(EditorFont {
            family: SharedString::new_static(CODE_FONT),
            size: CODE_SIZE,
        })
    };
}

pub fn editor_font() -> EditorFont {
    EDITOR_FONT.with_borrow(Clone::clone)
}

/// Of the text in the editor, in whole pixels.
pub fn line_height() -> f32 {
    let size = EDITOR_FONT.with_borrow(|font| font.size);
    (size * LINE_SPACING).round()
}

/// `None` is the app's own choice. [`apply`] brings it to the rest of the
/// interface.
pub fn set_editor_font(family: Option<&str>, size: Option<f32>) {
    EDITOR_FONT.set(EditorFont {
        family: family.unwrap_or(CODE_FONT).to_owned().into(),
        size: size.unwrap_or(CODE_SIZE),
    });
}

#[derive(Deserialize)]
struct Tokens {
    themes: Themes,
}

#[derive(Deserialize)]
struct Themes {
    light: Palette,
    dark: Palette,
    kotoba: Palette,
}

#[derive(Deserialize)]
struct Palette {
    dark: bool,
    colors: HashMap<Role, String>,
}

static PALETTES: LazyLock<[Palette; 3]> = LazyLock::new(|| {
    let tokens: Tokens = serde_json::from_str(include_str!("../../../docs/design/tokens.json"))
        .expect("tokens.json is checked by a test");
    [
        tokens.themes.light,
        tokens.themes.dark,
        tokens.themes.kotoba,
    ]
});

/// The theme on screen, as an index into [`PALETTES`]. Only the main thread
/// uses it; it is atomic so that it can be a static.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// The colour a role has in the theme on screen.
pub fn color(role: Role) -> Rgba {
    gpui_kit::rgb(PALETTES[ACTIVE.load(Ordering::Relaxed)].value(role))
}

/// Puts a theme on screen: the app's own colours, the component library's, and
/// the parts macOS draws. Call it again when the system's appearance changes.
pub fn apply(choice: ThemeChoice, cx: &mut App) {
    // A fixed theme forces the appearance of menus and the title bar; Auto
    // hands it back to the system.
    let (index, forced) = match choice {
        ThemeChoice::Auto => {
            cx.set_window_appearance(None);
            let dark = matches!(
                cx.window_appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            );
            (usize::from(dark), None)
        }
        ThemeChoice::Light => (0, Some(WindowAppearance::Light)),
        ThemeChoice::Dark => (1, Some(WindowAppearance::Dark)),
        ThemeChoice::Kotoba => (2, Some(WindowAppearance::Light)),
    };
    if forced.is_some() {
        cx.set_window_appearance(forced);
    }
    ACTIVE.store(index, Ordering::Relaxed);

    let palette = &PALETTES[index];
    let mode = if palette.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    // The first call creates the library's global theme.
    if !cx.has_global::<Theme>() {
        Theme::change(mode, None, cx);
    }
    let theme = Theme::global_mut(cx);
    let config = Rc::new(palette.component_config());
    if palette.dark {
        theme.dark_theme = config;
    } else {
        theme.light_theme = config;
    }
    Theme::change(mode, None, cx);
    cx.refresh_windows();
}

/// The parts of the preview. Beside the editor there is less room, and the
/// first two headings are smaller.
pub fn preview_style(beside_editor: bool) -> TextViewStyle {
    use Role::*;
    let c = |role: Role| Hsla::from(color(role));
    let style = StyleRefinement::default;
    TextViewStyle::default()
        .with_dark(PALETTES[ACTIVE.load(Ordering::Relaxed)].dark)
        .with_foreground(c(Text))
        // Done tasks and list marks.
        .with_muted_foreground(c(TextSecondary))
        // Also the boxes of done tasks.
        .with_link(c(Indigo))
        .with_link_hover(c(Accent))
        .with_selection(c(Selection))
        .with_code_background(c(SurfaceMuted))
        .with_border(c(Border))
        .with_paragraph_gap(rems(if beside_editor { 0.75 } else { 0.875 }))
        .with_heading(move |level| {
            let heading = style()
                .font_family(HEADING_FONT)
                .font_weight(FontWeight::BOLD);
            match (level, beside_editor) {
                // Mostly the first line, which stands lower than the rest.
                (1, false) => heading
                    .text_size(px(30.))
                    .line_height(relative(1.3))
                    .pt(px(24.)),
                (1, true) => heading
                    .text_size(px(26.))
                    .line_height(relative(1.3))
                    .pt(px(12.)),
                (2, false) => heading.text_size(px(20.)).line_height(relative(1.4)),
                (2, true) => heading.text_size(px(19.)).line_height(relative(1.4)),
                (3, _) => heading.text_size(px(17.)),
                _ => heading.text_size(px(PREVIEW_SIZE)),
            }
        })
        .with_code_block(
            scrolling_sideways()
                .px(px(16.))
                .py(px(12.))
                .rounded(px(8.))
                .border_0()
                .text_size(px(13.))
                .line_height(px(21.))
                .whitespace_nowrap(),
        )
        .with_inline_code(HighlightStyle {
            color: Some(c(SyntaxString)),
            background_color: Some(c(SurfaceMuted)),
            ..Default::default()
        })
        .with_inline_code_style(
            style()
                .font_family(editor_font().family)
                .px(px(5.))
                .py(px(1.))
                .rounded(px(4.)),
        )
        // The marks of lists, and the boxes of open tasks.
        .with_list_style(style().text_color(c(TextMuted)))
        .with_blockquote_style(
            style()
                .border_l(px(3.))
                .border_color(c(BorderStrong))
                .pl(px(16.))
                .py(px(2.))
                .text_color(c(TextSecondary)),
        )
        .with_table(scrolling_sideways().rounded(px(8.)))
        .with_table_head(style().bg(c(SurfaceMuted)).text_color(c(Text)))
}

/// For what does not fit a narrow window: long lines of code, wide tables.
fn scrolling_sideways() -> StyleRefinement {
    let mut style = StyleRefinement::default();
    style.overflow.x = Some(Overflow::Scroll);
    style
}

impl Palette {
    fn hex(&self, role: Role) -> &str {
        &self.colors[&role]
    }

    fn value(&self, role: Role) -> u32 {
        u32::from_str_radix(self.hex(role).trim_start_matches('#'), 16)
            .expect("tokens.json is checked by a test")
    }

    /// The component library's theme, made of the same roles.
    fn component_config(&self) -> ThemeConfig {
        serde_json::from_value(self.component_json()).expect("a test reads every theme")
    }

    fn component_json(&self) -> Value {
        use Role::*;
        let c = |role: Role| self.hex(role);
        let by_name = |colors: &[(&str, Role)]| -> Map<String, Value> {
            let colors = colors.iter();
            colors
                .map(|(name, role)| (name.to_string(), c(*role).into()))
                .collect()
        };
        let colors = by_name(&[
            ("background", Surface),
            ("foreground", Text),
            ("border", Border),
            ("input.border", BorderStrong),
            ("caret", Indigo),
            ("ring", Indigo),
            ("drag.border", Indigo),
            ("link", Indigo),
            ("link.hover", Accent),
            ("muted.background", SurfaceMuted),
            ("muted.foreground", TextMuted),
            ("accent.background", Selected),
            ("accent.foreground", Text),
            ("popover.background", Surface),
            ("popover.foreground", Text),
            ("primary.background", AccentFill),
            ("primary.foreground", OnAccent),
            ("secondary.background", SurfaceMuted),
            ("secondary.foreground", Text),
            ("secondary.hover.background", Hover),
            ("secondary.active.background", Selected),
            ("selection.background", Selection),
            ("list.background", Surface),
            ("list.hover.background", Hover),
            ("list.active.background", IndigoSoft),
            ("list.active.border", Indigo),
            ("danger.background", AccentFill),
            ("danger.foreground", OnAccent),
            ("warning.background", Notice),
            ("warning.foreground", NoticeSoft),
            ("info.background", Indigo),
            ("info.foreground", IndigoSoft),
            ("scrollbar.background", Surface),
            ("scrollbar.thumb.background", BorderStrong),
            ("scrollbar.thumb.hover.background", TextMuted),
            ("tab_bar.background", Ground),
            ("tab_bar.segmented.background", Hover),
            ("tab.background", Ground),
            ("tab.foreground", TextSecondary),
            ("tab.active.background", Surface),
            ("tab.active.foreground", Text),
            ("title_bar.background", Ground),
            ("title_bar.border", Ground),
        ]);
        let mut syntax = by_name(&[
            ("keyword", SyntaxKeyword),
            ("tag", SyntaxType),
            ("string", SyntaxString),
            ("string.escape", SyntaxNumber),
            ("string.regex", SyntaxString),
            ("string.special", SyntaxString),
            ("string.special.symbol", SyntaxString),
            ("text.literal", SyntaxString),
            ("text.code.span", SyntaxString),
            ("number", SyntaxNumber),
            ("boolean", SyntaxNumber),
            ("constant", SyntaxNumber),
            ("comment", SyntaxComment),
            ("comment.doc", SyntaxComment),
            ("function", SyntaxFunction),
            ("attribute", SyntaxFunction),
            ("type", SyntaxType),
            ("constructor", SyntaxType),
            ("enum", SyntaxType),
            ("property", Text),
            ("variable", Text),
            ("variable.special", SyntaxNumber),
            ("embedded", Text),
            ("operator", Text),
            ("punctuation", Text),
            ("punctuation.bracket", Text),
            // In Markdown: the marks of emphasis and code spans.
            ("punctuation.delimiter", SyntaxType),
            // Heading marks.
            ("punctuation.special", SyntaxKeyword),
            // List marks and task boxes.
            ("punctuation.list_marker", SyntaxNumber),
            ("link_text", SyntaxFunction),
            ("link_uri", SyntaxComment),
        ]);
        for color in syntax.values_mut() {
            *color = json!({ "color": *color });
        }
        for (name, style) in [
            ("title", json!({ "color": c(Text), "font_weight": 700 })),
            (
                "emphasis",
                json!({ "color": c(Text), "font_style": "italic" }),
            ),
            (
                "emphasis.strong",
                json!({ "color": c(Text), "font_weight": 700 }),
            ),
        ] {
            syntax.insert(name.into(), style);
        }
        let highlight = json!({
            "editor.foreground": c(Text),
            "editor.background": c(Surface),
            "editor.active_line.background": c(SurfaceMuted),
            "editor.line_number": c(TextMuted),
            "editor.active_line_number": c(Text),
            "error": c(Accent),
            "warning": c(Notice),
            "info": c(Indigo),
            "hint": c(TextMuted),
            "syntax": syntax
        });
        json!({
            "name": "kotoba-note",
            "mode": if self.dark { "dark" } else { "light" },
            "font.family": UI_FONT,
            "mono_font.family": editor_font().family.as_str(),
            "mono_font.size": editor_font().size,
            "colors": colors,
            "highlight": highlight
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
    use gpui_kit::component::input::Rope;

    use super::Role::*;
    use super::*;

    const BODY: [Role; 5] = [Ground, Surface, SurfaceMuted, Hover, Selected];

    /// The pairs of `tools/check_tokens.py`: a colour, what it is seen on, and
    /// the least contrast.
    fn pairs() -> Vec<(Role, Role, f64)> {
        let mut pairs = Vec::new();
        let mut add = |role: Role, grounds: &[Role], least: f64| {
            pairs.extend(grounds.iter().map(|ground| (role, *ground, least)));
        };
        for role in [Text, TextSecondary, TextMuted] {
            add(role, &BODY, 4.5);
        }
        add(Text, &[AccentSoft, IndigoSoft, Selection], 4.5);
        add(TextSecondary, &[AccentSoft, NoticeSoft, Selection], 4.5);
        add(Accent, &[Ground, Surface, SurfaceMuted], 4.5);
        add(Accent, &[AccentSoft], 3.0);
        add(
            Indigo,
            &[Ground, Surface, SurfaceMuted, IndigoSoft, Selection],
            4.5,
        );
        add(OnAccent, &[AccentFill], 4.5);
        add(Notice, &[NoticeSoft, Surface], 4.5);
        add(MatchText, &[MatchGround], 4.5);
        add(MatchCurrentText, &[MatchCurrentGround], 4.5);
        add(Selection, &[Surface], 1.5);
        add(MatchCurrentGround, &[MatchGround], 1.5);
        add(BorderStrong, &[Surface], 1.5);
        for role in [
            SyntaxKeyword,
            SyntaxString,
            SyntaxNumber,
            SyntaxComment,
            SyntaxFunction,
            SyntaxType,
        ] {
            add(role, &[Surface, SurfaceMuted, Selection], 4.5);
        }
        pairs
    }

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let value = f64::from(color >> shift & 0xFF) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_pair_in_use_is_readable() {
        let mut checked = 0;
        for (palette, name) in PALETTES.iter().zip(["light", "dark", "kotoba"]) {
            for (role, ground, least) in pairs() {
                let ratio = contrast(palette.value(role), palette.value(ground));
                assert!(
                    ratio >= least,
                    "{name}: {role:?} on {ground:?} is {ratio:.2}, needs {least}"
                );
                checked += 1;
            }
        }
        // The number the script reports. A pair added there belongs here too.
        assert_eq!(checked, 168);
    }

    #[test]
    fn every_theme_has_a_colour_for_every_role() {
        for palette in PALETTES.iter() {
            assert_eq!(palette.colors.len(), SyntaxType as usize + 1);
            for role in palette.colors.keys() {
                palette.value(*role);
            }
        }
    }

    #[test]
    fn the_component_library_accepts_every_theme() {
        for palette in PALETTES.iter() {
            assert_eq!(palette.component_config().mode.is_dark(), palette.dark);
        }
    }

    /// A mistake in the added Markdown rules would leave it all uncoloured.
    #[test]
    fn markdown_has_its_colours() {
        crate::markdown::extend_highlighting();
        let palette = &PALETTES[0];
        let theme: HighlightTheme = serde_json::from_value(json!({
            "name": "test",
            "appearance": "light",
            "style": palette.component_json()["highlight"],
        }))
        .unwrap();
        let text = "# Title\n\n- [x] `code`\n\n> quote\n";
        let mut highlighter = SyntaxHighlighter::new("markdown");
        highlighter.update(None, &Rope::from(text), None);
        let styles = highlighter.styles(&(0..text.len()), &theme);
        for (piece, role) in [
            ("#", SyntaxKeyword),
            ("Title", Text),
            ("-", SyntaxNumber),
            ("[x]", SyntaxNumber),
            ("code", SyntaxString),
            (">", SyntaxComment),
            ("quote", SyntaxComment),
        ] {
            let at = text.find(piece).unwrap();
            let style = styles.iter().find(|(range, _)| range.contains(&at));
            let shown = style.and_then(|(_, style)| style.color);
            let expected = Hsla::from(gpui_kit::rgb(palette.value(role)));
            assert_eq!(shown, Some(expected), "{piece}");
        }
    }
}
