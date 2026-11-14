# wdconv

[![CI](https://github.com/WDWaleed/wdconv/actions/workflows/ci.yml/badge.svg)](https://github.com/WDWaleed/wdconv/actions)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust: 1.85.0+](https://img.shields.io/badge/MSRV-1.85.0-orange.svg)](https://www.rust-lang.org)

`wdconv` is a reusable Rust library, plus a fast command-line interface (`wdconv-cli`), that compiles a structured folder of source documents into a cleanly formatted, valid **EPUB 3.3** publication with an automatically generated, properly nested Table of Contents.

---

## Features

- **Nested Hierarchy to TOC**: Subfolders at any depth produce matching nested Table of Contents sections and spine entries without arbitrary flattening.
- **EPUB 3.3 Conformance & Legacy Fallback**: Emits standard-compliant EPUB 3.3 publications with an XHTML5 Navigation Document (`nav.xhtml`), plus a legacy NCX (`toc.ncx`) fallback for older EPUB 2 e-readers.
- **Safe HTML-to-XHTML Normalization**:
  - Converts messy HTML into strict XML-compliant XHTML.
  - Strips insecure tags (`<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `<form>`).
  - Decodes foreign encodings (UTF-8, UTF-8 BOM, ISO-8859-1 / Latin-1, Shift-JIS, Windows-1252) into valid UTF-8.
  - Cleans typography, hoists anchored IDs out of stripped markup, and generates fallback chapter headings if none are present.
- **Content-Hashed Asset Pipeline**:
  - Discovers local images, deduplicates identical binaries via SHA-256 content hashes, and stores them in `OEBPS/images/`.
  - Missing or oversized images degrade gracefully to descriptive fallback text and emit diagnostics.
- **Link Rewriting & Scheme Allow-List**:
  - Rewrites internal cross-document links between source files (`href="subfolder/chapter.html#anchor"`) to EPUB internal package paths (`href="text/0002_chapter.xhtml#anchor"`).
  - External links are restricted to safe schemes (`http:`, `https:`, `mailto:`). Unsafe links (`javascript:`, `file:`, `data:`) are neutralized.
- **Internationalization & RTL**:
  - Full support for right-to-left (RTL) reading direction (Arabic, Hebrew, Persian, Urdu) with automatic language detection or explicit `--direction rtl`.
  - Validates BCP 47 language tags.
- **Accessibility Warnings**:
  - Inspects `<img>` elements and reports diagnostic warnings for missing `alt` attributes.
- **Deterministic & Reproducible**:
  - Deterministic natural sorting (`01_intro.html`, `02_chapter.html`, `10_epilogue.html`).
  - Reproducible ZIP archives with deterministic timestamp support (`SOURCE_DATE_EPOCH`) and deterministic UUID v5 generation.
- **Hardened Resource Limits**:
  - Safety caps on folder recursion depth, total scanned file count, file sizes, image sizes, and DOM nesting depth.
  - `#![forbid(unsafe_code)]` across the entire codebase.

---

## Installation

### CLI Tool

Install `wdconv` using `cargo`:

```bash
cargo install wdconv-cli
```

### Library Dependency

Add `wdconv` to your `Cargo.toml`:

```toml
[dependencies]
wdconv = "0.1.0"
```

---

## Quickstart

### 1. Command-Line Interface (`wdconv`)

```bash
# Basic compilation
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" -o book.epub

# Preview the planned table of contents without writing files (dry-run)
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" --dry-run

# Right-to-left language with multiple authors and custom language tag
wdconv ./arabic_novel -t "رواية جديدة" -a "مؤلف أول" -a "مؤلف ثان" -l ar --direction rtl

# Suppress divider pages for section folders
wdconv ./my_book -t "My Book" -a "Author" --section-pages none
```

#### CLI Options Reference

| Flag / Option | Description | Default |
|---|---|---|
| `INPUT_DIR` | Directory containing the source documents | *Required* |
| `-t, --title <TITLE>` | Primary book title | *Required* |
| `-a, --author <AUTHOR>` | Publication author (repeatable for multiple authors) | *Required* |
| `-o, --output <FILE>` | Output EPUB path | `./<title-slug>.epub` |
| `-l, --language <TAG>` | BCP 47 language tag (e.g. `en`, `ar`, `fr`, `zh`) | `en` |
| `--direction <auto\|ltr\|rtl>` | Reading progression direction | `auto` |
| `--section-pages <all\|none>` | Generate standalone divider pages for section folders | `all` |
| `--max-depth <N>` | Maximum allowed folder nesting depth | `32` |
| `--max-file-size <BYTES>` | Maximum individual source file size in bytes | `52428800` (50 MiB) |
| `--max-file-count <N>` | Maximum total number of scanned files | `10000` |
| `--max-image-size <BYTES>` | Maximum individual image size before degrading | `20971520` (20 MiB) |
| `--force` | Overwrite output file if it already exists | `false` |
| `--dry-run` | Print planned structure and TOC without writing files | `false` |
| `-v, --verbose` | Print detailed per-file progress and diagnostics | `false` |
| `-q, --quiet` | Suppress non-error output | `false` |

---

### 2. Rust Library Usage

#### Compile a Directory

```rust,no_run
use wdconv::{convert_dir, ConvertOptions, Direction, SectionPages};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ConvertOptions::builder()
        .title("The Rust Journey")
        .author("Jane Doe")
        .author("John Doe")
        .language("en")
        .direction(Direction::Ltr)
        .section_pages(SectionPages::All)
        .max_depth(16)
        .overwrite(true)
        .build()?;

    let report = convert_dir("./book_source", "book.epub", &options)?;

    println!(
        "Compiled {} chapters and {} assets with {} warnings.",
        report.chapters,
        report.assets,
        report.warnings.len()
    );

    Ok(())
}
```

#### Inspect or Dry-Run Plan

```rust,no_run
use wdconv::{plan_dir, ConvertOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ConvertOptions::builder()
        .title("Preview Book")
        .author("Jane Doe")
        .build()?;

    let plan = plan_dir("./book_source", &options)?;
    for entry in &plan.entries {
        println!("{:?} => {}", entry.kind, entry.title);
    }

    Ok(())
}
```

#### Programmatic Book Construction

```rust,no_run
use std::fs::File;
use wdconv::{write_epub, Book, Chapter, ChapterKind, Metadata, TocEntry};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let chapter = Chapter::new(
        0,
        ChapterKind::Content,
        "Introduction",
        "text/ch001.xhtml",
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" lang="en">
<head><title>Introduction</title></head>
<body><h1>Introduction</h1><p>Created programmatically.</p></body>
</html>"#,
    );

    let mut book = Book::new(Metadata::new("Custom Title", vec!["Author".into()], "en"));
    book.chapters.push(chapter);
    book.toc.push(TocEntry::new("Introduction", 0));

    let mut out = File::create("custom.epub")?;
    write_epub(&book, &mut out)?;
    Ok(())
}
```

See [`crates/wdconv/examples/basic.rs`](crates/wdconv/examples/basic.rs) for an end-to-end working example. Run it with:

```bash
cargo run --example basic -p wdconv
```

---

## Source Directory Layout

`wdconv` sorts files and folders using natural numeric sorting. Numeric prefixes separated by `_`, `-`, or spaces are automatically stripped from display titles in the Table of Contents.

```text
my_book/
├── 01_preface.html            # -> TOC: "Preface"
├── 02_getting_started/        # -> Section divider: "Getting Started"
│   ├── 01_installation.html   #   -> TOC: "Installation"
│   └── 02_quickstart.html     #   -> TOC: "Quickstart"
├── 03_advanced_topics/        # -> Section divider: "Advanced Topics"
│   ├── 01_memory.html         #   -> TOC: "Memory"
│   └── 02_concurrency.html    #   -> TOC: "Concurrency"
└── 04_conclusion.html         # -> TOC: "Conclusion"
```

- **Title Extraction Priority**:
  1. First non-empty `<h1>` in the document body.
  2. First non-empty `<h2>` in the document body.
  3. `<title>` tag in `<head>`.
  4. Prettified file stem (e.g. `01_my_chapter.html` -> `"My Chapter"`).
- If a document contains no heading tags, an `<h1>` heading with the derived title is cleanly prepended to the body.

---

## Security Model

`wdconv` operates safely on untrusted input documents:

- **Path Confinement**: Prevents path traversal vulnerabilities (`../` escaping the input or package directories).
- **Scheme Allow-List**: Only safe URL schemes (`http:`, `https:`, `mailto:`) are retained. Potentially dangerous schemes (`javascript:`, `file:`, `data:`, `vbscript:`) are neutralized to plain text.
- **Resource Limits**: Configurable caps guard against resource exhaustion (zip bombs, deep DOM recursion, huge assets, or massive file counts).
- **Strict Sandboxing**: Does not execute scripts, resolve external network resources, or evaluate dynamic styles.

---

## Repository Structure

- [`crates/wdconv`](crates/wdconv): The core reusable library.
- [`crates/wdconv-cli`](crates/wdconv-cli): The command-line executable.
- [`fixtures`](fixtures): Test suites covering flat structures, nested directories, images, link rewriting, foreign encodings, RTL, and empty bodies.

---

## Minimum Supported Rust Version (MSRV)

This crate requires **Rust 1.85.0** or newer.

---

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
