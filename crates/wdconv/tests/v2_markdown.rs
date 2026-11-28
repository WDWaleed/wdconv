#[path = "v2_common/mod.rs"]
mod v2_common;
use bumpalo::Bump;
use std::path::PathBuf;
use v2_common::*;
use wdconv::v2::{ConvertOptions, convert};
use wdconv_assets::AssetStore;
use wdconv_core::{ChapterEntry, Limits, Metadata, RawPolicy, Report, Result};
use wdconv_ir::{ChapterMeta, Event, ReadOutput};
use wdconv_readers::{ReadCtx, read_markdown};
use wdconv_writers::{
    BookPlan, ChapterProvider, MARKDOWN_LOSSY_NODES, MarkdownOptions, markdown_lossy_node_list,
    write_markdown,
};

fn fixture_book_md(tag: &str) -> PathBuf {
    let d = tmpdir(tag);
    write(
        &d,
        "01_intro/01_welcome.md",
        "---\ntitle: Welcome\n---\n# Welcome\n\nSee [core](../02_core/01_core.md) and ![pic](pic.png).\n\n- item a\n- item b\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\nFootnote here[^fn1].\n\n[^fn1]: The footnote text.\n",
    );
    write(&d, "01_intro/pic.png", png(1));
    write(
        &d,
        "02_core/01_core.md",
        "# Core Chapter\n\nCore chapter text.\n\n```rust\nfn main() { println!(\"hello\"); }\n```\n\n> blockquote content\n\n**strong** and *emphasis* and ~~strike~~.\n",
    );
    d
}

// ─────────────────────────────────────────────────────────────────
// 1. Basic round-trip: fixture → Markdown → check structure
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_basic_roundtrip() {
    let d = fixture_book_md("md-basic");
    let out = tmpdir("md-basic-out").join("book.md");

    let summary = convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        format: Some("markdown".into()),
        ..Default::default()
    })
    .expect("markdown convert must succeed");

    assert!(summary.chapters > 0, "must have chapters");
    assert!(out.is_file(), "output .md must exist");

    let text = std::fs::read_to_string(&out).expect("read output");
    // YAML front-matter
    assert!(text.starts_with("---\n"), "must have YAML front-matter");
    // ATX headings
    assert!(
        text.contains("# Welcome") || text.contains("## Welcome"),
        "heading survived"
    );
    // Link
    assert!(text.contains("[core]"), "link text survived");
    // Bold
    assert!(text.contains("**strong**"), "strong survived");
    // Em
    assert!(text.contains("*emphasis*"), "emphasis survived");
    // Strikethrough
    assert!(text.contains("~~strike~~"), "strikethrough survived");
    // Footnote reference
    assert!(text.contains("[^fn1]"), "footnote ref survived");
    // Footnote definition
    assert!(text.contains("The footnote text"), "footnote body survived");
    // Code fence
    assert!(text.contains("```"), "code fence survived");
    // Table
    assert!(
        text.contains("| x |") || text.contains("| 1 |"),
        "table row survived"
    );
    // Blockquote
    assert!(text.contains("> "), "blockquote survived");
}

// ─────────────────────────────────────────────────────────────────
// 2. Determinism: same input → byte-identical on two runs
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_determinism() {
    let d = fixture_book_md("md-det");
    let out1 = tmpdir("md-det-out1").join("book.md");
    let out2 = tmpdir("md-det-out2").join("book.md");

    convert(&ConvertOptions {
        input: d.clone(),
        output: out1.clone(),
        format: Some("markdown".into()),
        ..Default::default()
    })
    .expect("run1 must succeed");

    convert(&ConvertOptions {
        input: d.clone(),
        output: out2.clone(),
        format: Some("markdown".into()),
        ..Default::default()
    })
    .expect("run2 must succeed");

    let b1 = std::fs::read(&out1).expect("read run1");
    let b2 = std::fs::read(&out2).expect("read run2");
    assert_eq!(b1, b2, "markdown output must be deterministic");
}

// ─────────────────────────────────────────────────────────────────
// 3. Documented lossy nodes inventory
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_lossy_nodes_inventory_matches_docs() {
    assert!(!MARKDOWN_LOSSY_NODES.is_empty());
    let list = markdown_lossy_node_list();
    assert!(
        list.len() >= 7,
        "must have at least 7 documented lossy nodes"
    );

    let types: Vec<&str> = list.iter().map(|n| n.node_type).collect();
    assert!(types.contains(&"Callout"), "Callout must be documented");
    assert!(
        types.contains(&"Ruby / RubyText"),
        "Ruby must be documented"
    );
    assert!(
        types.contains(&"Table Colspan / Rowspan"),
        "Colspan/rowspan must be documented"
    );
    assert!(
        types.contains(&"Figure short-caption"),
        "Figure short-caption must be documented"
    );
    assert!(
        types.contains(&"RawBlock / RawInline"),
        "RawBlock must be documented"
    );
    assert!(
        types.contains(&"Table / Figure Caption"),
        "Table Caption must be documented"
    );
    assert!(
        types.contains(&"Underline / SmallCaps"),
        "Underline must be documented"
    );
    assert!(types.contains(&"Quoted"), "Quoted must be documented");

    for item in &list {
        assert!(
            !item.description.is_empty(),
            "missing description for {}",
            item.node_type
        );
    }
}

// ─────────────────────────────────────────────────────────────────
// 4. Lossy nodes execution: no crash, graceful degradation
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_lossy_nodes() {
    let d = tmpdir("md-lossy");
    write(
        &d,
        "01_chapter.md",
        "# Lossy Test\n\n> [!NOTE]\n> This is a callout.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nNormal paragraph with **bold** and *italic*.\n",
    );

    let out = tmpdir("md-lossy-out").join("book.md");
    let summary = convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        format: Some("markdown".into()),
        ..Default::default()
    })
    .expect("lossy convert must not panic");

    assert!(summary.chapters > 0);
    let text = std::fs::read_to_string(&out).expect("read output");
    assert!(
        text.contains("| A |") || text.contains("| 1 |"),
        "table survived"
    );
    assert!(text.contains(">"), "blockquote/callout content present");
}

// ─────────────────────────────────────────────────────────────────
// 5. Injection safety: special chars in metadata
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_injection_safety() {
    let d = tmpdir("md-inj");
    write(&d, "01_chapter.md", "# Hello\n\nContent.\n");

    let out = tmpdir("md-inj-out").join("book.md");
    let summary = convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        format: Some("markdown".into()),
        title: Some("Attack \"title\" with \\backslash".into()),
        authors: vec!["Evil: Author\nWith: Newline".into()],
        ..Default::default()
    })
    .expect("injection-safety convert must succeed");

    assert!(summary.chapters > 0);
    let text = std::fs::read_to_string(&out).expect("read output");
    assert!(text.starts_with("---\n"), "has front matter");
    assert!(text.contains("title:"), "has title field");
}

// ─────────────────────────────────────────────────────────────────
// 6. Extension resolution
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_extension_resolution() {
    let d = fixture_book_md("md-ext");
    let out = tmpdir("md-ext-out").join("book.md");

    let summary = convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        format: None,
        ..Default::default()
    })
    .expect("extension-based resolve must succeed");

    assert!(summary.chapters > 0);
    assert!(out.is_file(), "output must be a file");
}

// ─────────────────────────────────────────────────────────────────
// 7. Multi-chapter separator
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_multi_chapter_separator() {
    let d = fixture_book_md("md-sep");
    let out = tmpdir("md-sep-out").join("book.md");

    convert(&ConvertOptions {
        input: d.clone(),
        output: out.clone(),
        format: Some("markdown".into()),
        ..Default::default()
    })
    .expect("multi-chapter must succeed");

    let text = std::fs::read_to_string(&out).expect("read output");
    let separators = text.matches("\n---\n").count();
    assert!(
        separators >= 1,
        "expect at least one chapter separator (---), got {separators}"
    );
}

// ─────────────────────────────────────────────────────────────────
// 8. Images directory: assets copied to images/
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_images_directory() {
    let d = tmpdir("md-img");
    write(&d, "01_intro.md", "# Intro\n\n![My Image](photo.png)\n");
    write(&d, "photo.png", png(42));

    let out_dir = tmpdir("md-img-out");
    let out_file = out_dir.join("book.md");

    let summary = convert(&ConvertOptions {
        input: d.clone(),
        output: out_file.clone(),
        format: Some("markdown".into()),
        ..Default::default()
    })
    .expect("convert with image must succeed");

    assert_eq!(summary.assets, 1, "must record 1 asset");
    let images_dir = out_dir.join("images");
    assert!(images_dir.is_dir(), "images/ directory must be created");

    let entries: Vec<_> = std::fs::read_dir(&images_dir).unwrap().flatten().collect();
    assert_eq!(entries.len(), 1, "images/ must contain 1 copied image");

    let md_text = std::fs::read_to_string(&out_file).unwrap();
    assert!(
        md_text.contains("images/"),
        "markdown image URL must use images/ prefix"
    );
}

// ─────────────────────────────────────────────────────────────────
// 9. Corpus idempotence: md -> IR -> md -> IR -> md
// ─────────────────────────────────────────────────────────────────
#[test]
fn markdown_corpus_idempotence() {
    let d = tmpdir("md-corpus");
    let corpus_content = r#"---
title: "Corpus Document"
lang: en
---

# Heading Level 1 {#h1}

## Heading Level 2 {#h2}

### Heading Level 3

Paragraph with **bold**, *italic*, ~~strikethrough~~, `inline code`, and a [link](https://example.com "Example").

Another paragraph with a footnote[^fn_note] and citation [@knuth84; -@lamport94].

[^fn_note]: This is the footnote body text.

> Blockquote line 1.
> Blockquote line 2.

```rust
fn add(a: i32, b: i32) -> i32 {
    a + b
}
```

- Bullet item 1
- Bullet item 2
- Bullet item 3

1. Numbered item 1
2. Numbered item 2

| Header 1 | Header 2 | Header 3 |
|---|---|---|
| Cell A | Cell B | Cell C |
| Cell D | Cell E | Cell F |

$$\int_0^\infty e^{-x^2} dx = \frac{\sqrt{\pi}}{2}$$

Inline math: $E = mc^2$.
"#;

    write(&d, "corpus.md", corpus_content);

    let out1 = tmpdir("md-corp-out1").join("pass1.md");
    convert(&ConvertOptions {
        input: d.join("corpus.md"),
        output: out1.clone(),
        format: Some("markdown".into()),
        title: Some("Corpus Document".into()),
        ..Default::default()
    })
    .expect("pass 1 must succeed");

    // Pass 2: pass1.md -> pass2.md
    let out2 = tmpdir("md-corp-out2").join("pass2.md");
    convert(&ConvertOptions {
        input: out1.clone(),
        output: out2.clone(),
        format: Some("markdown".into()),
        title: Some("Corpus Document".into()),
        ..Default::default()
    })
    .expect("pass 2 must succeed");

    // Pass 3: pass2.md -> pass3.md
    let out3 = tmpdir("md-corp-out3").join("pass3.md");
    convert(&ConvertOptions {
        input: out2.clone(),
        output: out3.clone(),
        format: Some("markdown".into()),
        title: Some("Corpus Document".into()),
        ..Default::default()
    })
    .expect("pass 3 must succeed");

    let text2 = std::fs::read_to_string(&out2).expect("read pass2");
    let text3 = std::fs::read_to_string(&out3).expect("read pass3");

    // Idempotence requirement: second and third passes must produce byte-identical markdown
    assert_eq!(
        text2, text3,
        "Pass 2 and Pass 3 Markdown output must be byte-identical (idempotent)"
    );
}

// ─────────────────────────────────────────────────────────────────
// 10. Direct IR idempotence: md -> IR1 -> md1 -> IR2 -> md2 -> IR3
// ─────────────────────────────────────────────────────────────────
struct MemProvider<'a> {
    events: Vec<Event<'a>>,
}

impl<'a> ChapterProvider for MemProvider<'a> {
    fn with_chapter(
        &self,
        _entry: &ChapterEntry,
        f: &mut dyn FnMut(ReadOutput<'_>) -> Result<()>,
    ) -> Result<()> {
        let events_iter: wdconv_ir::EventStream<'_> = Box::new(self.events.iter().copied().map(Ok));
        f(ReadOutput {
            meta: ChapterMeta::default(),
            events: events_iter,
        })
    }
}

#[test]
fn markdown_pure_ir_idempotence() {
    let source = r#"# Section Title {#sec}

Paragraph with **bold**, *italic*, and `code`.

- item 1
- item 2

| Col 1 | Col 2 |
|---|---|
| Val 1 | Val 2 |
"#;

    let arena1 = Bump::new();
    let assets = AssetStore::new();
    let report = Report::new();
    let limits = Limits::default();
    let root = PathBuf::from(".");
    let ctx1 = arena1.alloc(ReadCtx {
        assets: &assets,
        report: &report,
        root: &root,
        base_dir: &root,
        limits: &limits,
        raw: RawPolicy::Strip,
        source: "test.md",
    });

    // 1. Read source -> IR1
    let ro1 = read_markdown(&arena1, source, ctx1);
    let events1: Vec<Event<'_>> = ro1.events.map(|r| r.unwrap()).collect();

    // 2. Write IR1 -> md1
    let plan = BookPlan {
        meta: Metadata {
            title: "Test".into(),
            authors: vec![],
            language: "en".into(),
            identifier: None,
            direction: wdconv_core::Direction::Ltr,
            modified: None,
        },
        chapters: vec![ChapterEntry {
            index: 0,
            source: PathBuf::from("test.md"),
            dirs: vec![],
            stem: "test".into(),
            byte_range: None,
        }],
    };
    let prov1 = MemProvider { events: events1 };
    let mut md1_buf = Vec::new();
    let opts = MarkdownOptions::default();
    write_markdown(&prov1, &plan, &assets, &opts, &report, &mut md1_buf).unwrap();
    let md1_str = String::from_utf8(md1_buf).unwrap();

    // 3. Read md1 -> IR2
    let arena2 = Bump::new();
    let ctx2 = arena2.alloc(ReadCtx {
        assets: &assets,
        report: &report,
        root: &root,
        base_dir: &root,
        limits: &limits,
        raw: RawPolicy::Strip,
        source: "test.md",
    });
    let ro2 = read_markdown(&arena2, &md1_str, ctx2);
    let events2: Vec<Event<'_>> = ro2.events.map(|r| r.unwrap()).collect();

    // 4. Write IR2 -> md2
    let prov2 = MemProvider {
        events: events2.clone(),
    };
    let mut md2_buf = Vec::new();
    write_markdown(&prov2, &plan, &assets, &opts, &report, &mut md2_buf).unwrap();
    let md2_str = String::from_utf8(md2_buf).unwrap();

    // 5. Read md2 -> IR3
    let arena3 = Bump::new();
    let ctx3 = arena3.alloc(ReadCtx {
        assets: &assets,
        report: &report,
        root: &root,
        base_dir: &root,
        limits: &limits,
        raw: RawPolicy::Strip,
        source: "test.md",
    });
    let ro3 = read_markdown(&arena3, &md2_str, ctx3);
    let events3: Vec<Event<'_>> = ro3.events.map(|r| r.unwrap()).collect();

    // Assert: md1_str == md2_str AND events2 == events3!
    assert_eq!(
        md1_str, md2_str,
        "Markdown text must be identical between pass 1 and pass 2"
    );
    assert_eq!(
        events2, events3,
        "IR events must be identical between pass 2 and pass 3"
    );
}
