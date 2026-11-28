//! Milestone M03 Gate Test Suite:
//! - Front-matter corpus (nested keys, unicode, malformed -> diagnostic with line)
//! - Precedence tests (chapter vs book, front-matter vs heading vs stem)

use wdconv_core::front_matter::*;
use wdconv_core::model::Metadata;

#[test]
fn test_yaml_flat_scalars() {
    let input = r#"---
title: "The Great Gatsby"
author: 'F. Scott Fitzgerald'
lang: en-US
year: 1925
draft: false
rating: 4.8
---
# Chapter One
In my younger and more vulnerable years...
"#;

    let (fm_opt, body) = parse_front_matter(input).expect("parse valid yaml");
    let fm = fm_opt.expect("front matter exists");

    assert_eq!(fm.title.as_deref(), Some("The Great Gatsby"));
    assert_eq!(fm.language.as_deref(), Some("en-US"));
    assert_eq!(
        fm.fields.get("author").and_then(|v| v.as_str()),
        Some("F. Scott Fitzgerald")
    );
    assert_eq!(
        fm.fields.get("year").and_then(|v| match v {
            FrontMatterValue::Number(n) => Some(n.as_str()),
            _ => None,
        }),
        Some("1925")
    );
    assert_eq!(
        fm.fields.get("draft").and_then(|v| v.as_bool()),
        Some(false)
    );
    assert!(body.starts_with("# Chapter One"));
}

#[test]
fn test_yaml_nested_keys_and_lists() {
    let input = r#"---
title: Advanced Topics
tags:
  - rust
  - epub
  - compilation
settings:
  toc: true
  depth: 3
  format:
    engine: "typst"
    vector_fonts: true
---
Body text here.
"#;

    let (fm_opt, body) = parse_front_matter(input).expect("parse nested yaml");
    let fm = fm_opt.expect("front matter exists");

    assert_eq!(fm.title.as_deref(), Some("Advanced Topics"));

    // Check list
    let tags = fm
        .fields
        .get("tags")
        .and_then(|v| v.as_list())
        .expect("tags list");
    assert_eq!(tags.len(), 3);
    assert_eq!(tags[0].as_str(), Some("rust"));
    assert_eq!(tags[1].as_str(), Some("epub"));
    assert_eq!(tags[2].as_str(), Some("compilation"));

    // Check nested map
    let settings = fm
        .fields
        .get("settings")
        .and_then(|v| v.as_map())
        .expect("settings map");
    assert_eq!(settings.get("toc").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(
        settings.get("depth").and_then(|v| match v {
            FrontMatterValue::Number(n) => Some(n.as_str()),
            _ => None,
        }),
        Some("3")
    );

    let format_map = settings
        .get("format")
        .and_then(|v| v.as_map())
        .expect("format map");
    assert_eq!(
        format_map.get("engine").and_then(|v| v.as_str()),
        Some("typst")
    );
    assert_eq!(
        format_map.get("vector_fonts").and_then(|v| v.as_bool()),
        Some(true)
    );

    assert_eq!(body.trim(), "Body text here.");
}

#[test]
fn test_yaml_flow_styles() {
    let input = r#"---
title: Flow Style Chapter
keywords: [testing, differential, "harness"]
config: { theme: dark, compact: true }
---
Content
"#;

    let (fm_opt, _) = parse_front_matter(input).expect("parse flow yaml");
    let fm = fm_opt.expect("front matter exists");

    let keywords = fm
        .fields
        .get("keywords")
        .and_then(|v| v.as_list())
        .expect("keywords list");
    assert_eq!(keywords.len(), 3);
    assert_eq!(keywords[0].as_str(), Some("testing"));
    assert_eq!(keywords[1].as_str(), Some("differential"));
    assert_eq!(keywords[2].as_str(), Some("harness"));

    let config = fm
        .fields
        .get("config")
        .and_then(|v| v.as_map())
        .expect("config map");
    assert_eq!(config.get("theme").and_then(|v| v.as_str()), Some("dark"));
    assert_eq!(config.get("compact").and_then(|v| v.as_bool()), Some(true));
}

#[test]
fn test_unicode_front_matter_corpus() {
    // Cyrillic, CJK, Arabic RTL, Diacritics, Emoji
    let input = r#"---
title: "Глава 1: Война и мир"
subtitle: "第一章：宇宙の起源"
author: "نجيب محفوظ"
location: "São Paulo, Brasil 🇧🇷"
lang: ar-EG
---
النص يبدأ هنا...
"#;

    let (fm_opt, body) = parse_front_matter(input).expect("parse unicode yaml");
    let fm = fm_opt.expect("front matter exists");

    assert_eq!(fm.title.as_deref(), Some("Глава 1: Война и мир"));
    assert_eq!(
        fm.fields.get("subtitle").and_then(|v| v.as_str()),
        Some("第一章：宇宙の起源")
    );
    assert_eq!(
        fm.fields.get("author").and_then(|v| v.as_str()),
        Some("نجيب محفوظ")
    );
    assert_eq!(
        fm.fields.get("location").and_then(|v| v.as_str()),
        Some("São Paulo, Brasil 🇧🇷")
    );
    assert_eq!(fm.language.as_deref(), Some("ar-EG"));
    assert!(body.starts_with("النص يبدأ هنا..."));
}

#[test]
fn test_toml_front_matter() {
    let input = r#"+++
title = "TOML Formatted Chapter"
lang = "fr-FR"
count = 42
publish = true

[metadata]
reviewer = "Dr. Marie Curie"
tags = ["science", "physics"]

[chapter.options]
numbered = false
+++
Le contenu commence ici...
"#;

    let (fm_opt, body) = parse_front_matter(input).expect("parse toml front matter");
    let fm = fm_opt.expect("front matter exists");

    assert_eq!(fm.title.as_deref(), Some("TOML Formatted Chapter"));
    assert_eq!(fm.language.as_deref(), Some("fr-FR"));
    assert_eq!(
        fm.fields.get("count").and_then(|v| match v {
            FrontMatterValue::Number(n) => Some(n.as_str()),
            _ => None,
        }),
        Some("42")
    );
    assert_eq!(
        fm.fields.get("publish").and_then(|v| v.as_bool()),
        Some(true)
    );

    let meta = fm
        .fields
        .get("metadata")
        .and_then(|v| v.as_map())
        .expect("metadata map");
    assert_eq!(
        meta.get("reviewer").and_then(|v| v.as_str()),
        Some("Dr. Marie Curie")
    );

    let tags = meta
        .get("tags")
        .and_then(|v| v.as_list())
        .expect("tags list");
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[0].as_str(), Some("science"));
    assert_eq!(tags[1].as_str(), Some("physics"));

    let chapter = fm
        .fields
        .get("chapter")
        .and_then(|v| v.as_map())
        .expect("chapter map");
    let opts = chapter
        .get("options")
        .and_then(|v| v.as_map())
        .expect("options map");
    assert_eq!(opts.get("numbered").and_then(|v| v.as_bool()), Some(false));

    assert!(body.starts_with("Le contenu commence ici..."));
}

#[test]
fn test_malformed_front_matter_diagnostics_with_lines() {
    // 1. Unclosed opening fence
    let unclosed = "---\ntitle: Missing Close\nbody text\n";
    let err = parse_front_matter(unclosed).unwrap_err();
    assert_eq!(err.line, 1);
    assert!(err.message.contains("unclosed"));

    // 2. Unclosed quote on line 3
    let bad_quote = "---\ntitle: Ok\nauthor: \"Dangling quote\n---\nbody";
    let err = parse_front_matter(bad_quote).unwrap_err();
    assert_eq!(err.line, 3);
    assert!(err.message.contains("unclosed"));

    // 3. Bad mapping on line 3 (missing colon)
    let bad_yaml = "---\ntitle: Valid\nthis has no colon\n---\nbody";
    let err = parse_front_matter(bad_yaml).unwrap_err();
    assert_eq!(err.line, 3);
    assert!(err.message.contains("expected `key: value`"));

    // 4. Bad indentation on line 3 (unexpected indentation for sibling key)
    let bad_indent = "---\ntitle: Valid\n  unexpected_indent: 1\n---\nbody";
    let err = parse_front_matter(bad_indent).unwrap_err();
    assert_eq!(err.line, 3);
    assert!(err.message.contains("unexpected indentation"));

    // 5. TOML missing equals on line 3
    let bad_toml = "+++\ntitle = \"Valid\"\nnot_toml_line\n+++\nbody";
    let err = parse_front_matter(bad_toml).unwrap_err();
    assert_eq!(err.line, 3);
    assert!(err.message.contains("expected `key = value`"));
}

#[test]
fn test_chapter_title_precedence() {
    // Case 1: Front matter title wins over # heading and stem
    let title1 = resolve_chapter_title(
        Some("Explicit Front Matter Title"),
        Some("Heading Title"),
        "01_chapter_one",
    );
    assert_eq!(title1, "Explicit Front Matter Title");

    // Case 2: In absence of front matter title, first # heading wins over stem
    let title2 = resolve_chapter_title(None, Some("Heading Title"), "01_chapter_one");
    assert_eq!(title2, "Heading Title");

    // Case 3: Empty front matter title falls back to heading
    let title3 = resolve_chapter_title(Some("   "), Some("Heading Title"), "01_chapter_one");
    assert_eq!(title3, "Heading Title");

    // Case 4: Neither front matter nor heading -> stem humanized
    let title4 = resolve_chapter_title(None, None, "01_chapter_one");
    assert_eq!(title4, "Chapter one");
}

#[test]
fn test_markdown_h1_extraction_ignores_code_fences() {
    let md = r#"```markdown
# Not A Real Heading
```
Some introductory paragraph.

# Actual Heading Title

More content.
"#;
    let h1 = extract_first_markdown_h1(md);
    assert_eq!(h1, Some("Actual Heading Title"));
}

#[test]
fn test_chapter_vs_book_metadata_precedence() {
    let book = Metadata {
        title: "Book Title from Config".into(),
        authors: vec!["Book Author".into()],
        language: "en-US".into(),
        ..Default::default()
    };

    // Chapter with its own front matter
    let chapter_src = r#"---
title: "Chapter 1: The Beginning"
lang: "ja-JP"
author: "Guest Contributor"
---
Chapter content.
"#;

    let (fm_opt, _) = parse_front_matter(chapter_src).unwrap();
    let fm = fm_opt.unwrap();

    // Chapter title resolved from front matter
    let chapter_title = resolve_chapter_title(fm.title.as_deref(), None, "01_beginning");
    assert_eq!(chapter_title, "Chapter 1: The Beginning");

    // Chapter language resolved from front matter overriding book language
    let chapter_lang = resolve_chapter_language(fm.language.as_deref(), &book.language);
    assert_eq!(chapter_lang, "ja-JP");

    // Book-level metadata must NEVER be mutated or overridden by chapter front matter
    assert_eq!(book.title, "Book Title from Config");
    assert_eq!(book.authors, vec!["Book Author"]);
    assert_eq!(book.language, "en-US");
}
