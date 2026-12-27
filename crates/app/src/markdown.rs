//! Colours in Markdown that the component library does not have.

use gpui_kit::component::highlighter::LanguageRegistry;

/// Task boxes look like the list marks before them, and quotes step back.
const RULES: &str = r#"
[(task_list_marker_checked) (task_list_marker_unchecked)] @punctuation.list_marker
(block_quote (paragraph) @comment)
[(block_quote_marker) (block_continuation)] @comment
"#;

/// Puts the rules before the library's own, because the first that fits wins.
/// Called before the first editor is made.
pub fn extend_highlighting() {
    let registry = LanguageRegistry::singleton();
    if let Some(mut markdown) = registry.language("markdown") {
        markdown.highlights = format!("{RULES}\n{}", markdown.highlights).into();
        registry.register("markdown", &markdown);
    }
}
