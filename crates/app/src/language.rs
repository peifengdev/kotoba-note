//! The interface language, and the texts that need more than one string.

use kotoba_note_core::notes::{Age, Length};
use rust_i18n::t;

/// The languages the app has, by the names of their files.
pub const LANGUAGES: [&str; 4] = ["en", "ja", "zh-CN", "zh-TW"];

/// Sets the language for the app and for the component library, which share
/// one setting. `None` follows the system.
pub fn apply(language: Option<&str>) {
    let system = sys_locale::get_locale();
    let wanted = language.or(system.as_deref());
    gpui_kit::component::set_locale(supported(wanted.unwrap_or_default()));
}

/// The nearest language the app has. Chinese goes by its script, or by the
/// region where none is given. Anything unknown is English.
fn supported(language: &str) -> &'static str {
    let mut parts = language.split(['-', '_']);
    match parts.next() {
        Some("ja") => "ja",
        Some("zh") => match parts.next() {
            Some("Hant" | "TW" | "HK" | "MO") => "zh-TW",
            _ => "zh-CN",
        },
        _ => "en",
    }
}

/// "82 words", or characters where the language counts those.
pub fn length(length: Length) -> String {
    let count = if t!("count.unit") == "characters" {
        length.characters
    } else {
        length.words
    };
    match count {
        1 => t!("count.one", count = count),
        _ => t!("count.other", count = count),
    }
    .into_owned()
}

/// "12 min ago".
pub fn age(age: Age) -> String {
    match age {
        Age::JustNow => t!("age.now"),
        Age::Minutes(count) => t!("age.minutes", count = count),
        Age::Hours(count) => t!("age.hours", count = count),
        Age::Yesterday => t!("age.yesterday"),
        Age::Date(date) => t!("age.date", month = month(date.month()), day = date.day()),
        Age::DateWithYear(date) => t!(
            "age.date_with_year",
            month = month(date.month()),
            day = date.day(),
            year = date.year()
        ),
    }
    .into_owned()
}

fn month(number: i8) -> String {
    t!(format!("month.{number}")).into_owned()
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use toml_edit::{DocumentMut, Item};

    use super::*;

    /// The strings of a language by key, the way the code writes the key.
    fn strings(language: &str) -> BTreeMap<String, String> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../locales")
            .join(format!("{language}.toml"));
        let document: DocumentMut = std::fs::read_to_string(path).unwrap().parse().unwrap();
        let mut strings = BTreeMap::new();
        for (section, items) in document.iter() {
            for (key, item) in items.as_table().unwrap() {
                let Item::Value(value) = item else {
                    panic!("{section}.{key}: a string is expected")
                };
                let text = value.as_str().unwrap().to_owned();
                strings.insert(format!("{section}.{key}"), text);
            }
        }
        strings
    }

    /// The `%{names}` in a string.
    fn parameters(text: &str) -> BTreeSet<&str> {
        text.split("%{")
            .skip(1)
            .filter_map(|rest| rest.split('}').next())
            .collect()
    }

    #[test]
    fn the_languages_have_the_same_strings() {
        let english = strings("en");
        for language in &LANGUAGES[1..] {
            let translated = strings(language);
            assert_eq!(
                english.keys().collect::<Vec<_>>(),
                translated.keys().collect::<Vec<_>>(),
                "{language}"
            );
            for (key, text) in &translated {
                assert!(!text.is_empty(), "{language}: {key}");
                // A date may leave the year to the language.
                assert_eq!(
                    parameters(text),
                    parameters(&english[key]),
                    "{language}: {key}"
                );
            }
        }
    }

    /// A key that does not exist would be shown to the user as it is.
    #[test]
    fn every_string_the_code_asks_for_exists() {
        let english = strings("en");
        let sources = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
        let mut asked = 0;
        for source in sources.unwrap() {
            let code = std::fs::read_to_string(source.unwrap().path()).unwrap();
            // Only the macro itself, not `assert!(` and the like. The key may
            // be on the next line.
            let code = code.replace(|c: char| c.is_whitespace(), " ");
            let calls = [" t!(", "(t!(", "&t!("].map(|start| code.split(start).skip(1));
            for call in calls.into_iter().flatten() {
                let Some(rest) = call.trim_start().strip_prefix('"') else {
                    continue;
                };
                let key = rest.split('"').next().unwrap();
                let is_key = |c: char| c.is_ascii_alphanumeric() || "._".contains(c);
                if key.contains('.') && key.chars().all(is_key) {
                    assert!(english.contains_key(key), "{key}");
                    asked += 1;
                }
            }
        }
        assert!(asked > 30, "found only {asked} strings");
    }

    #[test]
    fn the_system_language_picks_the_nearest_one() {
        for (system, expected) in [
            ("en-US", "en"),
            ("ja_JP", "ja"),
            ("zh-Hans-CN", "zh-CN"),
            ("zh-Hans-HK", "zh-CN"),
            ("zh-Hans-JP", "zh-CN"),
            ("zh_CN", "zh-CN"),
            ("zh-SG", "zh-CN"),
            ("zh", "zh-CN"),
            ("zh-Hant-TW", "zh-TW"),
            ("zh-Hant-JP", "zh-TW"),
            ("zh_TW", "zh-TW"),
            ("zh-HK", "zh-TW"),
            ("fr-FR", "en"),
            ("", "en"),
        ] {
            assert_eq!(supported(system), expected);
        }
    }
}
