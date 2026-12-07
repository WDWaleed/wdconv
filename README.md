# wdconv

**Fast, sandboxed Rust compiler for books, EPUB 3.3, Typst PDFs, and DOCX — embeddable in Python, Node, and C.**

[![CI](https://github.com/WDWaleed/wdconv/actions/workflows/ci.yml/badge.svg)](https://github.com/WDWaleed/wdconv/actions)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![EPUB 3.3](https://img.shields.io/badge/EPUB-3.3%20%E2%9C%93-green)](docs/feature_matrix.md)
[![EPUBCheck 5.1](https://img.shields.io/badge/EPUBCheck-5.1%20clean-green)](docs/benchmarking.md)
[![Rust: 1.89.0+](https://img.shields.io/badge/MSRV-1.89.0-orange.svg)](https://www.rust-lang.org)

`wdconv` is a streaming, deterministic publication compiler written in Rust. It turns folders or files of **Markdown**, **HTML**, **Typst** (markup subset), **AsciiDoc**, **Jupyter Notebooks** (`.ipynb`), **DOCX**, **EPUB**, or **Pandoc JSON** into **EPUB 3.3**, **Typst / PDF** (in-process, no LaTeX required), **HTML Docsite** (with offline search), **Single-Page HTML**, **DOCX**, **LaTeX**, and **Canonical Markdown** — from the CLI, Rust, C99, Python, or Node.js.

---

## Quick Start

**CLI**
```bash
cargo install wdconv-cli
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" -o book.epub
```

**Python**
```python
pip install wdconv
import wdconv

wdconv.convert("./my_book", "book.epub", title="The Rust Handbook", authors=["Jane Doe"])
epub_bytes = wdconv.convert_bytes(b"# Hello\n\nWorld", "markdown", "epub")
```

**Node / TypeScript**
```typescript
npm install wdconv
import { convert, convertBytes } from "wdconv";

await convert("./my_book", "book.epub", { title: "The Rust Handbook", authors: ["Jane Doe"] });
const epub = await convertBytes(Buffer.from("# Hello\n\nWorld"), "markdown", "epub");
```

**C (C99 ABI)**
```c
#include "wdconv.h"

int32_t rc = wdconv_convert_dir(NULL, "./my_book", "book.epub");
```

**Rust (`Cargo.toml`)**
```toml
[dependencies]
wdconv = "2.0.0"
```

---

## Why `wdconv`?

When compiling multi-hundred or thousand-chapter books, general-purpose converters load entire ASTs into garbage-collected heaps and flatten directory hierarchies. `wdconv` streams chapters one at a time through a pull-based IR pipeline (`ChapterProvider`), keeping peak RSS near $O(\text{largest chapter})$ while preserving folder-to-TOC hierarchy and deterministic byte-identical output.

| | `wdconv` | Pandoc (`3.8.3`) | Source |
|:--|:--:|:--:|:--|
| **Speed (1,000 ch Markdown → EPUB)** | **1.04 s** (19.14× faster) | 19.95 s | [docs/benchmarking.md §11](docs/benchmarking.md#112-fair-head-to-head-comparison-vs-pandoc-383) |
| **Peak RSS (1,000 ch Markdown → EPUB)** | **8.30 MB** (56.23× lower) | 466.69 MB | [docs/benchmarking.md §11](docs/benchmarking.md#112-fair-head-to-head-comparison-vs-pandoc-383) |
| **Speed (1,000 ch AsciiDoc → EPUB)** | **1.07 s** (24.45× faster) | 26.14 s | [docs/benchmarking.md §11](docs/benchmarking.md#112-fair-head-to-head-comparison-vs-pandoc-383) |
| **Peak RSS (1,000 ch AsciiDoc → EPUB)** | **8.00 MB** (54.30× lower) | 434.44 MB | [docs/benchmarking.md §11](docs/benchmarking.md#112-fair-head-to-head-comparison-vs-pandoc-383) |
| **EPUB version & validation** | **EPUB 3.3 (EPUBCheck 5.1.0: 0 errors)** | 50 broken-ref errors on nested Markdown | [docs/benchmarking.md §11.3](docs/benchmarking.md#113-epubcheck-510--multi-file-notes) |
| **Multi-file Jupyter (`.ipynb`) → EPUB** | **1,000 ch in 1.30 s (0 errors)** | Fails (`exit 93`) | [docs/benchmarking.md §11.3](docs/benchmarking.md#113-epubcheck-510--multi-file-notes) |
| **Typst PDF** | **In-process, no LaTeX** | Requires TeXLive | [docs/feature_matrix.md](docs/feature_matrix.md) |
| **Filter sandbox** | **Lua 5.4 / WASM sandboxed (32 MiB cap)** | Lua unsandboxed | [docs/feature_matrix.md](docs/feature_matrix.md) |
| **Python / Node / C embed** | **`pyo3`, `napi-rs`, C99 `cbindgen`** | Subprocess only | [docs/feature_matrix.md](docs/feature_matrix.md) |
| **License** | **MIT OR Apache-2.0** | GPL-2.0+ | [LICENSE-MIT](LICENSE-MIT) |

> See [docs/benchmarking.md](docs/benchmarking.md) for full methodology, IQR spreads, and 50/500/1,000/2,000-chapter budgets, and [docs/feature_matrix.md](docs/feature_matrix.md) for the complete capability and non-goal matrix.

---

## Features

- **8 Input Readers (`wdconv-readers`)**:
  - **Markdown** (CommonMark + GFM, YAML frontmatter, Pandoc `[@cite]` clusters, `{#id .class}` attributes, `$$` math, definition lists, sub/superscript).
  - **HTML / XHTML** (`html5ever` DOM normalization, encoding detection, script/event stripping).
  - **Typst** (read-only `typst-syntax` markup subset — never evaluates `#let`/`#import`/`#show`).
  - **AsciiDoc** (state-machine book subset, attributes, `ifdef`/`ifndef`, root-confined `include::` with cycle/depth guards).
  - **Jupyter Notebook** (`nbformat` v4 `.ipynb`, ANSI escape stripping, bounded base64 PNG extraction, `RawPolicy`-gated HTML outputs).
  - **DOCX** (`.docx` input with R-5/R-6 archive limits and OMML math), **Reverse-EPUB** (`.epub` 2/3), and **Pandoc JSON**.
- **9 Output Writers (`wdconv-writers`)**:
  - **EPUB 3.3** (`nav.xhtml` + NCX fallback, content-hashed assets, EPUBCheck 5.1.0 clean).
  - **PDF** (`--to pdf`, hermetic in-process Typst compiler with CJK/Arabic/Devanagari fonts).
  - **HTML Docsite** (`--to docsite` with offline client-side search & dark/light theme) and **Single-Page HTML** (`--to single-html`).
  - **DOCX** (`--to docx` with OMML math), **LaTeX** (`--to latex`), **Typst** (`--to typst`), **Canonical Markdown** (`--to markdown`), and **Pandoc JSON** (`--to pandoc-json`).
- **Academic & Publishing Pipeline**:
  - **Math Engine (`wdconv-academic`)**: LaTeX math → MathML Core (EPUB/HTML), native Typst math (PDF), and OMML (DOCX); 200/200 scientific formulas verified without fallback.
  - **Cross-References & CSL Citations**: Whole-book `CrossRefMap` (`#sec:...`, `#fig:...`, `#tbl:...`, `#eq:...`) and `hayagriva` + `citationberg` CSL bibliography formatting.
  - **Syntax Highlighting**: In-process `syntect` (`syn-*` CSS classes, 64 KB cap).
  - **Sandboxed Filters**: Lua 5.4 (`wdconv-lua`) and WebAssembly (`wdconv-wasm` via `wasmtime >= 50.0.2`) with 32 MiB memory caps, fuel/timeout watchdogs, and ReDoS guards.
  - **Parallel Determinism**: `-j1` vs `-jN` output is strictly byte-identical with `SOURCE_DATE_EPOCH`.
  - **RTL & Internationalization**: Auto-detected or `--direction rtl` (`ar`, `he`, `fa`, `ur`) with BCP 47 validation.
- **Native Language Bindings**:
  - **C99 ABI** (`crates/wdconv-ffi`, `include/wdconv.h`), **Python** (`bindings/python`, `pyo3` + `maturin`), and **Node.js / TypeScript** (`bindings/node`, `napi-rs`).

---

## CLI Usage & Options

```bash
# Compile a folder to EPUB 3.3
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" -o book.epub

# Compile to PDF via hermetic Typst engine
wdconv ./my_book -t "The Rust Handbook" -a "Jane Doe" -o book.pdf

# Compile AsciiDoc or Jupyter notebooks with explicit input format
wdconv ./notebooks -f ipynb --to epub -o course.epub

# Compile to a multi-page HTML docsite with client-side offline search
wdconv ./docs_source -o ./public_html --to docsite

# Split a single large Markdown file at level-2 headings (##)
wdconv ./large_novel.md -o novel.epub --split-level 2

# Build using wdconv.toml project configuration & parallel workers
wdconv build --config ./wdconv.toml -j 4

# Check external publishing tools (EPUBCheck, Typst, Pandoc, LuaLaTeX)
wdconv doctor
```

| Flag / Option | Description | Default |
|---|---|---|
| `INPUT_DIR` | Directory or file containing the source documents | *Required* |
| `-t, --title <TITLE>` | Primary publication title | Inferred from input stem or `wdconv.toml` |
| `-a, --author <AUTHOR>` | Publication author (repeatable for multiple authors) | Inferred from `wdconv.toml` or none |
| `-o, --output <FILE>` | Output file or directory path | `./<title-slug>.<ext>` |
| `-f, --from <FORMAT>` | Input reader override (`markdown`, `html`, `typst`, `asciidoc`, `ipynb`, `docx`, `epub`, `pandoc`) | Auto-detected by extension / sniff |
| `--to <FORMAT>` | Target format (`epub`, `pdf`, `docsite`, `single-html`, `html`, `markdown`, `typst`, `docx`, `latex`, `pandoc-json`) | Inferred from output extension |
| `--config <FILE>` | Path to a `wdconv.toml` configuration file | Auto-discovered in input root |
| `-j, --jobs <N>` | Number of parallel worker threads (`0` = auto-detect) | `1` (or from `wdconv.toml`) |
| `--split-level <N>` | Split a single input file at heading level N (1–6) | `0` (disabled) |
| `--toc [<BOOL>]` | Emit a table of contents / outline | `true` |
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

## Rust Library Usage

### File & Directory Pipeline (`wdconv::v2::convert`)

```rust,no_run
use std::path::PathBuf;
use wdconv::v2::{convert, ConvertOptions, ConvertSummary};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ConvertOptions {
        input: PathBuf::from("./book_source"),
        output: PathBuf::from("book.pdf"),
        title: Some("The Rust Journey".into()),
        authors: vec!["Jane Doe".into(), "John Doe".into()],
        language: Some("en".into()),
        jobs: Some(4),
        ..Default::default()
    };

    let summary: ConvertSummary = convert(&options)?;
    println!("Compiled {} chapters and {} assets ({} bytes).", summary.chapters, summary.assets, summary.bytes);
    Ok(())
}
```

### In-Memory Pipeline (`wdconv::v2::convert_in_memory`)

```rust,no_run
use std::path::PathBuf;
use wdconv::v2::{convert_in_memory, InMemoryOptions, MemoryChapter};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let chapters = vec![MemoryChapter {
        path: PathBuf::from("01_intro.md"),
        content: b"# Introduction\n\nHello from memory.".to_vec(),
    }];
    let opts = InMemoryOptions {
        output_format: "epub".into(),
        title: Some("In-Memory Book".into()),
        ..Default::default()
    };
    let output = convert_in_memory(&chapters, &[], &opts)?;
    println!("Generated {} EPUB bytes.", output.bytes.len());
    Ok(())
}
```

---

## Source Directory Layout

`wdconv` sorts files and folders using natural numeric sorting. Numeric prefixes separated by `_`, `-`, or spaces are stripped from display titles in the Table of Contents:

```text
my_book/
├── 01_preface.md              # -> TOC: "Preface"
├── 02_getting_started/        # -> Section divider: "Getting Started"
│   ├── 01_installation.md     #   -> TOC: "Installation"
│   └── 02_quickstart.adoc     #   -> TOC: "Quickstart"
└── 03_notebooks/              # -> Section divider: "Notebooks"
    └── 01_analysis.ipynb      #   -> TOC: "Analysis"
```

---

## Security Model

`wdconv` is designed to process untrusted input documents safely:

- **Zero `unsafe` in Core & Bindings:** `#![forbid(unsafe_code)]` across all Rust crates and Python/Node bindings (with C FFI `unsafe` strictly isolated to `crates/wdconv-ffi/src/ffi.rs` under `#![deny(unsafe_op_in_unsafe_fn)]`).
- **Path & Include Confinement:** Blocks `../` traversal and symlink escapes across assets, DOCX/EPUB archives, and AsciiDoc `include::` directives (R-7).
- **Non-Evaluating Typst Reader:** Parses Typst ASTs without executing `#let`, `#import`, `#show`, or arbitrary scripts (R-5).
- **Scheme Allow-List & Raw Policy:** Neutralizes `javascript:`, `file:`, `data:`, and `vbscript:` links; strips raw HTML/scripts by default (`--raw strip`).
- **Resource & Sandbox Caps:** Bounds nesting depth, file/output sizes (pre-decode base64 checks in Jupyter), and Lua/WASM filter memory & CPU time.

---

## Repository Structure

- [`crates/wdconv-core`](crates/wdconv-core): Shared error types, resource limits, and path utilities.
- [`crates/wdconv-ir`](crates/wdconv-ir): Streaming Intermediate Representation (`Event`, `Tag`, `Atom`) and arena allocator.
- [`crates/wdconv-assets`](crates/wdconv-assets): Content-hashed asset store (SHA-256 deduplication, thread-safe `&self` API).
- [`crates/wdconv-readers`](crates/wdconv-readers): Readers for Markdown, HTML, Typst, AsciiDoc, Jupyter `.ipynb`, DOCX, and EPUB.
- [`crates/wdconv-writers`](crates/wdconv-writers): Writers for EPUB 3.3, Typst, PDF, HTML Docsite, Single HTML, Markdown, DOCX, and LaTeX.
- [`crates/wdconv-academic`](crates/wdconv-academic): Academic math engine (MathML/Typst/OMML), cross-references, and CSL citations.
- [`crates/wdconv-pandoc`](crates/wdconv-pandoc): Bidirectional Pandoc JSON adapter.
- [`crates/wdconv-lua`](crates/wdconv-lua), [`crates/wdconv-wasm`](crates/wdconv-wasm), [`crates/wdconv-filter-sdk`](crates/wdconv-filter-sdk): Sandboxed Lua 5.4 and WebAssembly filter runtimes.
- [`crates/wdconv`](crates/wdconv): Public library facade (`convert`, `convert_in_memory`, planner, config, registries).
- [`crates/wdconv-cli`](crates/wdconv-cli): The `wdconv` command-line executable.
- [`crates/wdconv-ffi`](crates/wdconv-ffi): C99 ABI (`cdylib` / `staticlib`) and generated `include/wdconv.h`.
- [`bindings/python`](bindings/python) & [`bindings/node`](bindings/node): Native `pyo3` (`maturin`) and `napi-rs` bindings.
- [`crates/wdconv-testkit`](crates/wdconv-testkit): Dev-only testing utilities and corpus generators.
- [`docs/feature_matrix.md`](docs/feature_matrix.md) & [`docs/benchmarking.md`](docs/benchmarking.md): Authoritative Feature-Gap Matrix and Pandoc benchmark reports.

---

## Minimum Supported Rust Version (MSRV)

This workspace requires **Rust 1.89.0** or newer.

---

## License

Dual-licensed under either of:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
