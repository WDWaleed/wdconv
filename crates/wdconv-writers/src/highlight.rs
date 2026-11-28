//! Syntax highlighting engine powered by `syntect` with deterministic CSS classes
//! and a per-block size cap (M16).

use std::sync::OnceLock;
use syntect::highlighting::ThemeSet;
use syntect::html::{ClassStyle, ClassedHTMLGenerator, css_for_theme_with_class_style};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;
use wdconv_core::text::escape_text;
use wdconv_core::{Error, Result};

/// Maximum code block size (in bytes) eligible for syntax highlighting (64 KB).
pub const MAX_HIGHLIGHT_BYTES: usize = 64 * 1024;

/// Default `syntect` theme name used when none is configured.
pub const DEFAULT_HIGHLIGHT_THEME: &str = "InspiredGitHub";

const CLASS_STYLE: ClassStyle = ClassStyle::SpacedPrefixed { prefix: "syn-" };

fn syntax_set() -> &'static SyntaxSet {
    static SS: OnceLock<SyntaxSet> = OnceLock::new();
    SS.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme_set() -> &'static ThemeSet {
    static TS: OnceLock<ThemeSet> = OnceLock::new();
    TS.get_or_init(ThemeSet::load_defaults)
}

/// Highlight `text` for `lang` using deterministic CSS classes (`syn-*`).
///
/// Returns an error if `text.len() > MAX_HIGHLIGHT_BYTES` (`"highlight-too-large"`).
/// If `lang` is not recognized by `syntect`, returns XML/HTML-escaped plain text.
pub fn highlight_code(text: &str, lang: &str, _theme: &str) -> Result<String> {
    if text.len() > MAX_HIGHLIGHT_BYTES {
        return Err(Error::Write(format!(
            "highlight-too-large: code block ({} bytes) exceeds {MAX_HIGHLIGHT_BYTES} byte limit",
            text.len()
        )));
    }

    let ss = syntax_set();
    let syntax = match ss.find_syntax_by_token(lang.trim()) {
        Some(s) => s,
        None => {
            let mut escaped = String::with_capacity(text.len());
            escape_text(text, &mut escaped);
            return Ok(escaped);
        }
    };

    let mut generator = ClassedHTMLGenerator::new_with_class_style(syntax, ss, CLASS_STYLE);
    for line in LinesWithEndings::from(text) {
        generator
            .parse_html_for_line_which_includes_newline(line)
            .map_err(|e| Error::Write(format!("syntect highlight error: {e}")))?;
    }
    Ok(generator.finalize())
}

/// Generate deterministic CSS rules for `theme` matching the `syn-*` classes emitted by
/// [`highlight_code`]. Falls back to [`DEFAULT_HIGHLIGHT_THEME`] if `theme` is empty or unknown.
pub fn highlight_css(theme: &str) -> String {
    let ts = theme_set();
    let key = if theme.trim().is_empty() || theme == "default" {
        DEFAULT_HIGHLIGHT_THEME
    } else {
        theme.trim()
    };
    let chosen = ts
        .themes
        .get(key)
        .or_else(|| ts.themes.get(DEFAULT_HIGHLIGHT_THEME))
        .or_else(|| ts.themes.values().next());

    match chosen {
        Some(t) => css_for_theme_with_class_style(t, CLASS_STYLE).unwrap_or_default(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_and_escapes_html() {
        let code = "fn main() { let x = 1 < 2 && true; }\n";
        let html = highlight_code(code, "rust", DEFAULT_HIGHLIGHT_THEME).unwrap();
        assert!(
            html.contains("class=\"syn-"),
            "expected classed spans: {html}"
        );
        assert!(html.contains("&lt;"), "expected escaped '<': {html}");
        assert!(html.contains("&amp;"), "expected escaped '&': {html}");
        assert!(!html.contains(" < "), "raw '<' must be escaped: {html}");
    }

    #[test]
    fn unknown_language_falls_back_to_escaped_text() {
        let code = "<script>alert(1)</script>";
        let html = highlight_code(code, "nonexistent-lang-xyz", DEFAULT_HIGHLIGHT_THEME).unwrap();
        assert_eq!(html, "&lt;script&gt;alert(1)&lt;/script&gt;");
    }

    #[test]
    fn rejects_oversized_block() {
        let big = "a".repeat(MAX_HIGHLIGHT_BYTES + 1);
        let err = highlight_code(&big, "rust", DEFAULT_HIGHLIGHT_THEME).unwrap_err();
        assert!(err.to_string().contains("highlight-too-large"));
    }

    #[test]
    fn css_generation_is_deterministic() {
        let c1 = highlight_css(DEFAULT_HIGHLIGHT_THEME);
        let c2 = highlight_css(DEFAULT_HIGHLIGHT_THEME);
        assert_eq!(c1, c2);
        assert!(c1.contains(".syn-"));
    }
}
