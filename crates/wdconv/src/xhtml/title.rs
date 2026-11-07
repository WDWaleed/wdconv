//! Chapter title extraction and heading analysis.

use scraper::{Html, Selector};
use std::sync::LazyLock;

use crate::util::prettify_name;

static SEL_BODY_H1: LazyLock<Selector> = LazyLock::new(|| Selector::parse("body h1").unwrap());
static SEL_H1: LazyLock<Selector> = LazyLock::new(|| Selector::parse("h1").unwrap());
static SEL_BODY_H2: LazyLock<Selector> = LazyLock::new(|| Selector::parse("body h2").unwrap());
static SEL_H2: LazyLock<Selector> = LazyLock::new(|| Selector::parse("h2").unwrap());
static SEL_TITLE: LazyLock<Selector> = LazyLock::new(|| Selector::parse("title").unwrap());
static SEL_HEADINGS: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("h1, h2, h3, h4, h5, h6").unwrap());

/// Extracts chapter title following the priority chain and determines if any heading exists.
///
/// Priority chain:
/// 1. First non-empty `<h1>` in the body
/// 2. First non-empty `<h2>` in the body
/// 3. Non-empty `<title>`
/// 4. Prettified file stem
///
/// Returns `(title, has_body_heading)`.
///
/// # Examples
///
/// ```
/// use scraper::Html;
/// use wdconv::extract_chapter_title;
///
/// let html = Html::parse_document("<h1>Chapter 1: The Beginning</h1>");
/// let (title, has_heading) = extract_chapter_title(&html, "01_intro");
/// assert_eq!(title, "Chapter 1: The Beginning");
/// assert!(has_heading);
/// ```
#[must_use]
pub fn extract_chapter_title(html: &Html, file_stem: &str) -> (String, bool) {
    let has_heading = html.select(&SEL_HEADINGS).next().is_some();

    // 1. First <h1> (prefer in body, fall back to any <h1>)
    if let Some(h1_text) = html
        .select(&SEL_BODY_H1)
        .chain(html.select(&SEL_H1))
        .find_map(|el| clean_element_text(&el))
    {
        return (h1_text, has_heading);
    }

    // 2. First <h2> (prefer in body, fall back to any <h2>)
    if let Some(h2_text) = html
        .select(&SEL_BODY_H2)
        .chain(html.select(&SEL_H2))
        .find_map(|el| clean_element_text(&el))
    {
        return (h2_text, has_heading);
    }

    // 3. <title> in <head>
    if let Some(title_text) = html
        .select(&SEL_TITLE)
        .find_map(|el| clean_element_text(&el))
    {
        return (title_text, has_heading);
    }

    // 4. Prettified file stem
    let stem = prettify_name(file_stem);
    (stem, has_heading)
}

/// Extracts plain text from an element, strips inline tags, and collapses whitespace.
fn clean_element_text(element: &scraper::ElementRef) -> Option<String> {
    let mut text = String::new();
    for chunk in element.text() {
        text.push_str(chunk);
        text.push(' ');
    }
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");

    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_title_priority_h1() {
        let doc = Html::parse_document(
            "<html><head><title>Page Title</title></head><body><h1>Chapter One</h1><h2>Subtitle</h2></body></html>",
        );
        let (title, has_heading) = extract_chapter_title(&doc, "01_intro");
        assert_eq!(title, "Chapter One");
        assert!(has_heading);
    }

    #[test]
    fn test_title_priority_h2() {
        let doc = Html::parse_document(
            "<html><head><title>Page Title</title></head><body><h2>Sub Heading</h2><p>text</p></body></html>",
        );
        let (title, has_heading) = extract_chapter_title(&doc, "01_intro");
        assert_eq!(title, "Sub Heading");
        assert!(has_heading);
    }

    #[test]
    fn test_title_priority_head_title() {
        let doc = Html::parse_document(
            "<html><head><title>Document Title</title></head><body><p>No headings here</p></body></html>",
        );
        let (title, has_heading) = extract_chapter_title(&doc, "01_intro");
        assert_eq!(title, "Document Title");
        assert!(!has_heading);
    }

    #[test]
    fn test_title_priority_file_stem() {
        let doc = Html::parse_document("<html><body><p>Just text</p></body></html>");
        let (title, has_heading) = extract_chapter_title(&doc, "01_prologue_start");
        assert_eq!(title, "prologue start");
        assert!(!has_heading);
    }
}
