#![allow(unsafe_code)]
#[path = "v2_common/mod.rs"]
mod v2_common;
use std::io::Read;
use v2_common::*;
use wdconv::v2::{ConvertOptions, convert};

fn extract_toc_labels(epub_path: &std::path::Path) -> Vec<(usize, String)> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(epub_path).unwrap()).unwrap();
    let mut nav = String::new();
    z.by_name("OEBPS/nav.xhtml")
        .unwrap()
        .read_to_string(&mut nav)
        .unwrap();

    // Parse nav.xhtml using quick-xml to extract TOC item labels and their nesting depths.
    let mut r = quick_xml::Reader::from_str(&nav);
    let mut in_toc = false;
    let mut depth = 0usize;
    let mut current_text = String::new();
    let mut collecting_text = false;
    let mut items = Vec::new();

    loop {
        match r.read_event().unwrap() {
            quick_xml::events::Event::Start(e) => {
                let name = e.name();
                if name.as_ref() == b"nav" {
                    for attr in e.attributes() {
                        let attr = attr.unwrap();
                        if attr.key.as_ref() == b"id" && attr.value.as_ref() == b"toc" {
                            in_toc = true;
                        }
                    }
                } else if in_toc {
                    if name.as_ref() == b"ol" {
                        depth += 1;
                    } else if name.as_ref() == b"a" || name.as_ref() == b"span" {
                        collecting_text = true;
                        current_text.clear();
                    }
                }
            }
            quick_xml::events::Event::End(e) => {
                let name = e.name();
                if name.as_ref() == b"nav" && in_toc {
                    break;
                } else if in_toc {
                    if name.as_ref() == b"ol" {
                        depth = depth.saturating_sub(1);
                    } else if name.as_ref() == b"a" || name.as_ref() == b"span" {
                        collecting_text = false;
                        let trimmed = current_text.trim().to_string();
                        if !trimmed.is_empty() {
                            items.push((depth, trimmed));
                        }
                    }
                }
            }
            quick_xml::events::Event::Text(e) if collecting_text => {
                let t = e.unescape().unwrap();
                current_text.push_str(&t);
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    items
}

#[test]
fn split_file_toc_matches_hand_split_directory() {
    let d = tmpdir("split_vs_hand");

    // 1. Single large Markdown file to be split at split_level=2 (h1 and h2)
    let single_file_content = r#"---
title: The Great Book
---

# Introduction

Welcome to this book.

# Part 1

Overview of part 1.

## Chapter A

Content of chapter A.

## Chapter B

Content of chapter B.

# Part 2

Overview of part 2.

## Chapter C

Content of chapter C.
"#;
    let single_file_path = d.join("single.md");
    std::fs::write(&single_file_path, single_file_content).unwrap();

    let split_epub_path = d.join("out_split.epub");
    let split_opts = ConvertOptions {
        input: single_file_path,
        output: split_epub_path.clone(),
        split_level: Some(2),
        ..Default::default()
    };
    let split_summary = convert(&split_opts).expect("convert single split file");

    // 2. Hand-split multi-file directory
    let hand_dir = d.join("hand_split");
    write(
        &hand_dir,
        "01_introduction.md",
        "# Introduction\n\nWelcome to this book.\n",
    );
    write(
        &hand_dir,
        "02_part_1/01_chapter_a.md",
        "# Chapter A\n\nContent of chapter A.\n",
    );
    write(
        &hand_dir,
        "02_part_1/02_chapter_b.md",
        "# Chapter B\n\nContent of chapter B.\n",
    );
    write(
        &hand_dir,
        "03_part_2/01_chapter_c.md",
        "# Chapter C\n\nContent of chapter C.\n",
    );

    let hand_epub_path = d.join("out_hand.epub");
    let hand_opts = ConvertOptions {
        input: hand_dir,
        output: hand_epub_path.clone(),
        title: Some("The Great Book".into()),
        ..Default::default()
    };
    let hand_summary = convert(&hand_opts).expect("convert hand-split directory");

    assert!(split_summary.chapters >= 4);
    assert!(hand_summary.chapters >= 4);

    let split_toc = extract_toc_labels(&split_epub_path);
    let hand_toc = extract_toc_labels(&hand_epub_path);

    // Both TOCs must have identical structure:
    // (depth 1, "Introduction")
    // (depth 1, "Part 1")
    //   (depth 2, "Chapter A")
    //   (depth 2, "Chapter B")
    // (depth 1, "Part 2")
    //   (depth 2, "Chapter C")
    assert_eq!(
        split_toc,
        vec![
            (1, "Introduction".to_string()),
            (1, "Part 1".to_string()),
            (2, "Chapter A".to_string()),
            (2, "Chapter B".to_string()),
            (1, "Part 2".to_string()),
            (2, "Chapter C".to_string()),
        ],
        "split_toc does not match expected structure"
    );

    assert_eq!(
        hand_toc, split_toc,
        "split corpus TOC must be identical to hand-split TOC"
    );
}

#[test]
fn split_file_with_code_fences_and_preface() {
    let d = tmpdir("split_preface");
    let single_content = r#"This is preface text before any heading.

# First Chapter

Some text here.

```rust
# Not A Heading
fn main() {}
```

# Second Chapter

More text.
"#;
    let single_path = d.join("book.md");
    std::fs::write(&single_path, single_content).unwrap();

    let out_epub = d.join("out.epub");
    let opts = ConvertOptions {
        input: single_path,
        output: out_epub.clone(),
        split_level: Some(1),
        ..Default::default()
    };
    let summary = convert(&opts).expect("convert split file with preface");
    // Preface + First Chapter + Second Chapter = 3 chapters
    assert_eq!(summary.chapters, 3);

    let toc = extract_toc_labels(&out_epub);
    assert_eq!(
        toc,
        vec![
            (1, "Preface".to_string()),
            (1, "First Chapter".to_string()),
            (1, "Second Chapter".to_string()),
        ]
    );
}
