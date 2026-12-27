//! Which language a file is in, by its name.

use std::path::Path;

pub const MARKDOWN: &str = "markdown";
/// For the editor: no highlighting.
pub const PLAIN: &str = "text";

/// The highlighter's name for the language, `None` for plain text.
pub fn language_of(name: &str) -> Option<&'static str> {
    find(name).map(|(language, _)| language)
}

/// The name people use for the language.
pub fn language_name(name: &str) -> Option<&'static str> {
    find(name).map(|(_, name)| name)
}

/// A text to read. Its lines are wrapped and its words counted.
pub fn is_prose(path: &Path) -> bool {
    let Some(extension) = path.extension() else {
        return false;
    };
    let extension = extension.to_string_lossy().to_lowercase();
    matches!(extension.as_str(), "md" | "markdown" | "mdx" | "txt")
}

fn find(name: &str) -> Option<(&'static str, &'static str)> {
    let name = name.to_lowercase();
    match name.as_str() {
        "makefile" | "gnumakefile" => return Some(("make", "Makefile")),
        // Comments and assignments look the same there.
        ".gitignore" | ".dockerignore" | ".npmrc" | ".env" => return Some(("bash", "Shell")),
        _ if name.starts_with(".env.") => return Some(("bash", "Shell")),
        _ => {}
    }
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension {
        "md" | "markdown" | "mdx" => (MARKDOWN, "Markdown"),
        "rs" => ("rust", "Rust"),
        "ts" | "mts" | "cts" => ("typescript", "TypeScript"),
        "tsx" => ("tsx", "TSX"),
        "js" | "mjs" | "cjs" | "jsx" => ("javascript", "JavaScript"),
        "py" | "pyi" => ("python", "Python"),
        "go" => ("go", "Go"),
        "json" | "jsonc" => ("json", "JSON"),
        "toml" => ("toml", "TOML"),
        "yml" | "yaml" => ("yaml", "YAML"),
        "sh" | "bash" | "zsh" => ("bash", "Shell"),
        "html" | "htm" => ("html", "HTML"),
        // There is no grammar for Vue. As HTML, most of it comes out right.
        "vue" => ("html", "Vue"),
        "svelte" => ("svelte", "Svelte"),
        "css" => ("css", "CSS"),
        "scss" => ("css", "SCSS"),
        "sql" => ("sql", "SQL"),
        "c" | "h" => ("c", "C"),
        "cc" | "cpp" | "cxx" | "hpp" | "hxx" => ("cpp", "C++"),
        "cs" => ("csharp", "C#"),
        "java" => ("java", "Java"),
        "kt" | "kts" => ("kotlin", "Kotlin"),
        "swift" => ("swift", "Swift"),
        "rb" => ("ruby", "Ruby"),
        "php" => ("php", "PHP"),
        "lua" => ("lua", "Lua"),
        "graphql" | "gql" => ("graphql", "GraphQL"),
        "proto" => ("proto", "Protocol Buffers"),
        "diff" | "patch" => ("diff", "Diff"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::highlighter::LanguageRegistry;

    use super::*;

    /// A language whose grammar is not built in is shown without colours, and
    /// nothing else says so.
    #[test]
    fn the_grammar_of_every_language_is_built_in() {
        let names = [
            "Makefile",
            ".env",
            ".env.local",
            "a.md",
            "a.rs",
            "a.ts",
            "a.tsx",
            "a.js",
            "a.py",
            "a.go",
            "a.json",
            "a.toml",
            "a.yml",
            "a.sh",
            "a.html",
            "a.vue",
            "a.svelte",
            "a.css",
            "a.scss",
            "a.sql",
            "a.c",
            "a.cpp",
            "a.cs",
            "a.java",
            "a.kt",
            "a.swift",
            "a.rb",
            "a.php",
            "a.lua",
            "a.graphql",
            "a.proto",
            "a.diff",
        ];
        for name in names {
            let language = language_of(name).unwrap_or_else(|| panic!("{name}"));
            let grammar = LanguageRegistry::singleton().language(language);
            assert!(grammar.is_some(), "{name}: {language}");
        }
        assert_eq!(language_of("LICENSE"), None);
        assert_eq!(language_of("data.xyz"), None);
    }

    #[test]
    fn prose_is_what_people_read() {
        assert!(is_prose(Path::new("/a/README.MD")));
        assert!(!is_prose(Path::new("/a/main.rs")));
        assert!(!is_prose(Path::new("/a/md")));
    }
}
