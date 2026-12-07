# wdconv

[![CI](https://github.com/WDWaleed/wdconv/actions/workflows/ci.yml/badge.svg)](https://github.com/WDWaleed/wdconv/actions)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust: 1.89.0+](https://img.shields.io/badge/MSRV-1.89.0-orange.svg)](https://www.rust-lang.org)

`wdconv` is a reusable Rust library and fast command-line compiler that converts structured folders of source documents into **EPUB 3.3**, **PDF** (via hermetic Typst), **HTML Docsite**, **single-page HTML**, and **canonical Markdown** publications — with automatic, properly nested Table of Contents generation and a math engine producing MathML, Typst, and OMML.

---

## Why `wdconv`?

`wdconv` was born out of frustration with existing tools when compiling massive publications. When compiling web novels, documentation archives, or multi-volume epics with over a thousand chapters, general-purpose converters like Pandoc can take minutes and consume **up to 8 GB of RAM**, often freezing machines or crashing memory-capped CI runners. Furthermore, they flatten folder structures and frequently generate EPUBs with broken asset paths that fail digital bookstore distribution gates.

`wdconv` is purpose-built in Rust as a specialized, streaming publication compiler:

- **Minimal Memory Footprint:** Compiles 100 chapters in **under 9 MB of RAM** and 500 chapters in **~38 MB**, meaning even 2,000+ chapter novels compile smoothly without memory spikes.
- **Uncompromising Speed:** Up to **29× faster** than Pandoc, compiling hundreds of chapters in a single second.
- **Store-Ready Quality:** Passes official **W3C EPUBCheck 5.1** validation with **0 errors and 0 warnings** out of the box.
- **True Directory-to-TOC Hierarchy:** Folder nesting (`Volume 1/Chapter 1`) automatically becomes a collapsible, properly nested Table of Contents without custom scripts.
- **Zero Runtime Dependencies:** A single native binary with `#![forbid(unsafe_code)]` and no runtime engines (no Python, Java, or GHC).

### Quick Benchmark Comparison

| Metric | `wdconv` | Pandoc | Real-World Impact |
| :--- | :---: | :---: | :--- |
| **Speed (100 ch)** | **109 ms** | 2,284 ms | **19× faster** local builds and CI pipelines |
| **Speed (500 ch)** | **1.01 s** | 31.38 s | **29× faster** on large books and web novels |
| **Peak RAM (100 ch)** | **8.3 MB** | 152.5 MB | **18× less memory**; scales smoothly without multi-gigabyte bloat |
| **EPUBCheck 5.1** | **0 errors** | 99 errors | **100% compliant EPUB 3.3** ready for Amazon KDP / Apple Books |
| **TOC Hierarchy** | **Automatic** | Flattened | Preserves nested subfolders as collapsible sections |
| **Dependencies** | **Zero** | Haskell / GHC | Single self-contained native binary |

> See the full [Benchmark & Quality Report](docs/benchmarking.md) for complete methodology and large-corpus measurements.
>
> *Note on v2 Architecture (Horizon 2):* The v2 streaming pull-based IR pipeline compiles the 1,010-chapter `text-1000` corpus in **8.40 MB peak RSS** with 0 EPUBCheck errors, and scales to **2,000 chapters** at **10.22 MB** (`epub-plain`) / **10.37 MB** (`epub-assets`) peak RSS. See [docs/benchmarking.md](docs/benchmarking.md#10-horizon-2-corpus-validation-m22--1000--2000-chapters) for per-class budgets including `docx`.

---

## Features

- **Multi-Format Output (Architecture v2)**:
  - **EPUB 3.3**: Standard compliant e-books with navigation landmarks, accessibility metadata, MathML/SVG manifest properties.
  - **PDF (via hermetic Typst compiler, `--to pdf`)**: Pixel-accurate, publication-quality PDFs with bundled CJK/Arabic/Devanagari font support and deterministic builds.
  - **HTML Docsite (`--to docsite`)**: Multi-page documentation website with collapsible sidebar navigation, light/dark theme toggle, and client-side offline search.
  - **Single-Page HTML (`--to html`)**: Standalone single-file HTML document with embedded CSS and internal fragment linking.
  - **Canonical Markdown (`--to md`)**: Normalized, idempotent ATX Markdown with GFM pipe tables, Pandoc footnotes, and documented lossy node inventory.
  - **DOCX (`--to docx`, plus `.docx` input reader)**: ECMA-376 Word documents with styles, numbering, tables, footnotes, OMML math, tracked-change policies, and R-6 archive safety.
  - **LaTeX (`--to latex`)**: 15-character escaping engine, `booktabs` tables, `\cite`/`\ref`, and math passthrough.
  - **Reverse-EPUB Reader**: Reads `.epub` 2/3 archives back into the IR pipeline with nav/NCX support and archive-bomb limits.
  - **Sandboxed Filters (`wdconv-lua`, `wdconv-wasm`)**: Pandoc-compatible Lua 5.4 and WASM filter pipelines with 32 MiB memory caps, watchdogs/fuel metering, and ReDoS guards.
  - **Academic Cross-References & Citations**: Cross-chapter `[@fig:...]`/`[@sec:...]` numbering and CSL bibliography formatting via `hayagriva` + `citationberg`.
  - **CLI Project & Diagnostic Tools**: `wdconv doctor`, `wdconv filter test <file>`, and `wdconv build` (`wdconv.toml` project mode).
- **Math Engine (M12, `wdconv-academic`)**:
  - Automatically parses LaTeX math (`$...$`, `$$...$$`) into a typed intermediate representation (`MathTree`).
  - Emits W3C MathML Core for EPUB and HTML (setting `properties="mathml"` on the manifest).
  - Emits native Typst math (`$ ... $`) for PDF output with strict code-injection guards.
  - Emits Office Open XML Math (OMML) for DOCX output.
  - Validated against a 200-formula real-world scientific corpus achieving 100% zero-fallback conversion.
- **Parallel Compilation (M08)**:
  - Bounded multi-worker pool with ordered commit.
  - Output is strictly byte-identical between `-j1` and `-j8` across 100 randomized runs.
- **Configuration Files (M09)**:
  - Hierarchical `wdconv.toml` configuration with `extends` inheritance and environment variable expansion (`${VAR:-default}`).
  - Strict schema validation rejecting unknown keys.
- **Extended Markdown Input (M08b)**:
  - Pandoc citation syntax (`[@key; -@suppress]`), `{#id .class}` attribute blocks on code/images/tables/math, definition lists, and subscript/superscript (`~sub~`, `^super^`).
- **Vendored Client-Side Search (M10)**:
  - HTML Docsite output includes a zero-dependency client-side search engine queryable offline via `file:///` without CORS issues.
- **Nested Hierarchy to TOC**: Subfolders at any depth produce matching nested Table of Contents sections and spine entries without arbitrary flattening.
- **EPUB 3.3 Conformance & Legacy Fallback**: Emits standard-compliant EPUB 3.3 publications with an XHTML5 Navigation Document (`nav.xhtml`), plus a legacy NCX (`toc.ncx`) fallback for older EPUB 2 e-readers.
- **Safe HTML-to-XHTML Normalization**:
  - Converts messy HTML into strict XML-compliant XHTML.
  - Strips insecure tags (`<script>`, `<style>`, `<iframe>`, `<object>`, `<embed>`, `<form>`).
  - Decodes foreign encodings (UTF-8, UTF-8 BOM, ISO-8859-1 / Latin-1, Shift-JIS, Windows-1252) into valid UTF-8.
  - Cleans typography, hoists anchored IDs out of stripped markup, and generates fallback chapter headings if none are present.
- **Content-Hashed Asset Pipeline**:
  - Discovers local images (PNG, JPEG, GIF, **SVG**), deduplicates identical binaries via SHA-256 content hashes, and stores them in `OEBPS/images/`.
  - Missing or oversized images degrade gracefully to descriptive fallback text and emit diagnostics.
- **Cover Image Support**: Automatically discovers a cover image at the root of the input directory (`cover.png`, `cover.jpg`, `cover.jpeg`, `cover.gif`, `cover.svg`), or accept an explicit path via `--cover`. Embeds it with the EPUB `properties="cover-image"` manifest entry.
- **Custom CSS Stylesheets**: Inject per-book typography, fonts, and branding via `--css <FILE>`. Custom rules are appended to the built-in stylesheet inside `styles/main.css`.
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
  - Reproducible ZIP archives with deterministic timestamp support (`SOURCE_DATE_EPOCH`) and deterministic UUID v5 generation from a custom `--identifier-seed`.
  - Set an explicit `--identifier` (UUID, ISBN, or URI) for stable publication IDs across builds.
- **Structured Logging**: Real-time progress events via the [`tracing`](https://docs.rs/tracing) ecosystem. Use `--verbose` for per-file DEBUG traces or `--quiet` for errors only.
- **Extensible Format Registry**: Plug in custom format converters (`FormatConverter` trait + `ConverterRegistry`) to support additional input formats beyond HTML.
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
# Basic EPUB compilation
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" -o book.epub

# Compile to PDF via hermetic Typst engine
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" -o book.pdf

# Compile to a multi-page HTML docsite with client-side offline search
wdconv ./docs_source -o ./public_html --to docsite

# Compile to a single standalone HTML document
wdconv ./my_book -o book.html

# Compile to canonical ATX Markdown with GFM pipe tables
wdconv ./my_book -o clean.md

# Split a single large Markdown file into chapters at level-2 headings (##)
wdconv ./large_novel.md -o novel.epub --split-level 2

# Configuration-driven compilation using local wdconv.toml
wdconv ./my_project --config ./wdconv.toml -o output.epub

# Parallel build with 4 worker threads (deterministic byte-for-byte output)
wdconv ./my_book -j 4 -o book.epub

# Right-to-left language with multiple authors and custom language tag
wdconv ./arabic_novel -t "رواية جديدة" -a "مؤلف أول" -a "مؤلف ثان" -l ar --direction rtl

# Preview the planned structure without writing files (dry-run)
wdconv ./my_book --dry-run
```

#### CLI Options Reference

| Flag / Option | Description | Default |
|---|---|---|
| `INPUT_DIR` | Directory or file containing the source documents | *Required* |
| `-t, --title <TITLE>` | Primary publication title | Inferred from input stem or `wdconv.toml` |
| `-a, --author <AUTHOR>` | Publication author (repeatable for multiple authors) | Inferred from `wdconv.toml` or none |
| `-o, --output <FILE>` | Output file or directory path | `./<title-slug>.<ext>` |
| `--to <FORMAT>` | Target format (`epub`, `pdf`, `docsite`, `html`, `md`, `typst`) | Inferred from output extension |
| `--config <FILE>` | Path to a `wdconv.toml` configuration file | Auto-discovered in input root |
| `-j, --jobs <N>` | Number of parallel worker threads (0 = auto-detect CPU count) | `1` (or from `wdconv.toml`) |
| `--split-level <N>` | Split a single input file into chapters at heading level N (1–6) | none |
| `--toc` | Emit a table of contents / outline | `true` |
| `--raw <allow\|strip\|escape>` | Policy for raw HTML / unsafe markup blocks | `strip` |
| `-l, --language <TAG>` | BCP 47 language tag (e.g. `en`, `ar`, `fr`, `zh`) | `en` |
| `--direction <auto\|ltr\|rtl>` | Reading progression direction | `auto` |
| `--section-pages <all\|none>` | Generate standalone divider pages for section folders | `all` |
| `--cover <FILE>` | Path to cover image (overrides auto-discovered `cover.{png,jpg,gif,svg}`) | Auto-discovered |
| `--css <FILE>` | Path to a custom CSS stylesheet (appended to built-in styles) | none |
| `--identifier <STRING>` | Explicit unique publication identifier (UUID, ISBN, or URI) | Auto-generated UUID v5 |
| `--identifier-seed <STRING>` | Seed string for deterministic UUID v5 generation | none |
| `--max-depth <N>` | Maximum allowed folder nesting depth | `32` |
| `--max-file-size <BYTES>` | Maximum individual source file size in bytes | `52428800` (50 MiB) |
| `--max-file-count <N>` | Maximum total number of scanned files | `10000` |
| `--max-image-size <BYTES>` | Maximum individual image size before degrading to alt text | `20971520` (20 MiB) |
| `--force` | Overwrite output file or directory if it already exists | `false` |
| `--dry-run` | Print planned structure and TOC without writing files | `false` |
| `-v, --verbose` | Print detailed per-file progress and diagnostics (DEBUG level) | `false` |
| `-q, --quiet` | Suppress non-error output | `false` |

---

### 2. Rust Library Usage

#### Modern Universal Pipeline (`wdconv::v2`)

The v2 pipeline provides high-performance, pull-based compilation to any supported format (EPUB, PDF, HTML, Docsite, Markdown) with strict memory bounds:

```rust,no_run
use std::path::PathBuf;
use wdconv::v2::{convert, ConvertOptions, ConvertSummary};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ConvertOptions {
        input: PathBuf::from("./book_source"),
        output: PathBuf::from("book.pdf"), // extension selects PDF output
        title: Some("The Rust Journey".into()),
        authors: vec!["Jane Doe".into(), "John Doe".into()],
        language: Some("en".into()),
        jobs: Some(4), // 4 parallel worker threads with deterministic ordered commit
        ..Default::default()
    };

    let summary: ConvertSummary = convert(&options)?;

    println!(
        "Compiled {} chapters and {} assets ({} bytes) with {} warnings.",
        summary.chapters,
        summary.assets,
        summary.bytes,
        summary.warnings()
    );

    for diagnostic in &summary.diagnostics {
        eprintln!("{diagnostic}");
    }

    Ok(())
}
```

#### Legacy Direct EPUB API

The v1 directory converter remains available for backwards-compatible EPUB generation:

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

    for warning in &report.warnings {
        eprintln!("Warning: {warning}");
    }

    Ok(())
}
```

#### Inspect Warnings with `plan_dir_with_report`

Use `plan_dir_with_report` to inspect the planned structure and any diagnostics before compiling:

```rust,no_run
use wdconv::{plan_dir_with_report, ConvertOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ConvertOptions::builder()
        .title("Preview Book")
        .author("Jane Doe")
        .build()?;

    let (plan, report) = plan_dir_with_report("./book_source", &options)?;
    for entry in &plan.entries {
        println!("{:?} => {}", entry.kind, entry.title);
    }
    for warning in &report.warnings {
        eprintln!("Warning: {warning}");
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

#### Structured Diagnostics

All warnings implement `Display` for easy reporting. `WarningKind` has dedicated variants (e.g. `SymlinkSkipped`, `MissingAlt`, `OversizedImage`) for programmatic filtering:

```rust,no_run
use wdconv::WarningKind;

for warning in &report.warnings {
    // Print using the standard Display impl: "path/to/file: MissingAlt: ..."
    eprintln!("{warning}");

    // Or pattern-match on the kind for custom handling
    if warning.kind == WarningKind::SymlinkSkipped {
        // handle symlink notice specifically
    }
}
```

#### Custom Format Converters

Register custom format converters to extend input format support beyond HTML:

```rust,no_run
use std::sync::Arc;
use wdconv::{
    Context, ConvertedDoc, ConverterRegistry, ConvertOptions, Error, FormatConverter, SourceFile,
};

struct MarkdownConverter;

impl FormatConverter for MarkdownConverter {
    fn name(&self) -> &'static str {
        "markdown"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["md", "markdown"]
    }

    fn to_html(&self, src: &SourceFile, _ctx: &mut Context) -> Result<ConvertedDoc, Error> {
        let content = std::fs::read_to_string(&src.path)
            .map_err(|e| Error::io(e, &src.path))?;
        // Convert Markdown content into intermediate HTML
        let html = format!("<h1>{}</h1><p>{content}</p>", src.rel_path.display());
        Ok(ConvertedDoc::new(html))
    }
}

let mut registry = ConverterRegistry::with_defaults();
registry.register(Arc::new(MarkdownConverter));

let options = ConvertOptions::builder()
    .title("My Book")
    .author("Author")
    .converter_registry(registry)
    .build()?;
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

- [`crates/wdconv-core`](crates/wdconv-core): Shared error types, resource limits, and path utilities.
- [`crates/wdconv-ir`](crates/wdconv-ir): Streaming Intermediate Representation (`Event`, `Tag`, `Atom`) and arena allocator.
- [`crates/wdconv-assets`](crates/wdconv-assets): Content-hashed asset store (SHA-256 deduplication, thread-safe `&self` API).
- [`crates/wdconv-readers`](crates/wdconv-readers): Pull-based Markdown and HTML readers (lazy, $O(1)$ memory per chapter).
- [`crates/wdconv-writers`](crates/wdconv-writers): Writers for EPUB 3.3, Typst source, PDF, HTML Docsite, single HTML, and Markdown.
- [`crates/wdconv-academic`](crates/wdconv-academic): Academic math engine: LaTeX parser, `MathTree`, and MathML/Typst/OMML emitters.
- [`crates/wdconv-pandoc`](crates/wdconv-pandoc): Pandoc JSON adapter for differential testing against Pandoc's AST.
- [`crates/wdconv`](crates/wdconv): Public library facade: pipeline, planner, configuration, and reader/writer registries.
- [`crates/wdconv-cli`](crates/wdconv-cli): The `wdconv` command-line executable.
- [`crates/wdconv-testkit`](crates/wdconv-testkit): Shared testing utilities, temporary workspaces, and corpus generators.
- [`fixtures`](fixtures): Test suites covering flat structures, nested directories, images, RTL, and security vectors.
- [`bench`](bench): Benchmarking suite (corpus generator, Criterion microbenchmarks, differential test harness, budgets).
- [`docs`](docs): Documentation, architecture specifications, benchmark reports, and milestone reports.

---

## Minimum Supported Rust Version (MSRV)

This crate requires **Rust 1.89.0** or newer.

---

## License

Licensed under the **GNU Affero General Public License v3.0** ([LICENSE](LICENSE)).
