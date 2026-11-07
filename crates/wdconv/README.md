# wdconv

Reusable Rust library for compiling structured documents into cleanly formatted, standard-compliant **EPUB 3.3** publications with an automatically generated, properly nested Table of Contents.

[![Crates.io](https://img.shields.io/crates/v/wdconv.svg)](https://crates.io/crates/wdconv)
[![Documentation](https://docs.rs/wdconv/badge.svg)](https://docs.rs/wdconv)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](../../LICENSE-MIT)
[![Rust: 1.85.0+](https://img.shields.io/badge/MSRV-1.85.0-orange.svg)](https://www.rust-lang.org)

---

## Features

- **Nested Hierarchy to TOC**: Subfolders at any depth produce matching nested Table of Contents sections without arbitrary flattening.
- **EPUB 3.3 Conformance**: Generates valid EPUB 3.3 packages (`version="3.0"`) with an XHTML5 Navigation Document (`nav.xhtml`), plus legacy NCX (`toc.ncx`) fallback for EPUB 2 readers.
- **HTML-to-XHTML Normalization**: Sanitizes markup, strips active scripts and styles, normalizes typography, and transcodes foreign encodings (Latin-1, Shift-JIS, UTF-8 with BOM) into valid UTF-8 XML.
- **Content-Hashed Asset Store**: Discovers and deduplicates local images using SHA-256 hashes, with automatic fallback for oversized or missing assets.
- **Link Rewriting**: Automatically maps relative links between source documents to their corresponding EPUB spine paths.
- **Right-to-Left (RTL) Support**: Full RTL spine progression and document styling for Arabic, Hebrew, Persian, Urdu, etc.
- **Accessibility Diagnostics**: Reports missing image `alt` attributes and malformed links.
- **Safe by Construction**: `#![forbid(unsafe_code)]` with strict configurable limits on DOM depth, file sizes, image sizes, and recursion depth.

---

## Installation

Add `wdconv` to your `Cargo.toml`:

```toml
[dependencies]
wdconv = "0.1.0-beta.1"
```

---

## Quickstart

```rust,no_run
use wdconv::{convert_dir, ConvertOptions, Direction, SectionPages};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ConvertOptions::builder()
        .title("My Publication")
        .author("Jane Doe")
        .language("en")
        .direction(Direction::Ltr)
        .section_pages(SectionPages::All)
        .build()?;

    let report = convert_dir("./source_folder", "output.epub", &options)?;

    println!(
        "Compiled {} chapters, {} assets with {} warnings.",
        report.chapters,
        report.assets,
        report.warnings.len()
    );

    Ok(())
}
```

### In-Memory Book Construction

```rust,no_run
use std::fs::File;
use wdconv::{write_epub, Book, Chapter, ChapterKind, Metadata, TocEntry};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let chapter = Chapter::new(
        0,
        ChapterKind::Content,
        "Chapter 1",
        "text/ch001.xhtml",
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" lang="en">
<head><title>Chapter 1</title></head>
<body><h1>Chapter 1</h1><p>Hello world.</p></body>
</html>"#,
    );

    let mut book = Book::new(Metadata::new("Title", vec!["Author".into()], "en"));
    book.chapters.push(chapter);
    book.toc.push(TocEntry::new("Chapter 1", 0));

    let mut out = File::create("book.epub")?;
    write_epub(&book, &mut out)?;
    Ok(())
}
```

---

## Examples

Run the bundled example with:

```bash
cargo run --example basic -p wdconv
```

---

## Minimum Supported Rust Version (MSRV)

This crate requires **Rust 1.85.0** or newer.

---

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](../../LICENSE-APACHE))
- MIT license ([LICENSE-MIT](../../LICENSE-MIT))

at your option.
