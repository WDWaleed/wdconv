# wdconv

`wdconv` is a reusable Rust library, plus a thin command-line interface, that compiles a structured folder of source documents into a cleanly formatted, valid EPUB 3.3 publication with an automatically generated, properly nested table of contents.

## Features

- **Library-First Architecture:** Reusable `wdconv` library crate with clean API layers, and a thin `wdconv-cli` tool.
- **Arbitrary Nesting:** Subfolders at any depth produce matching nested Table of Contents sections without arbitrary flattening.
- **EPUB 3.3 Conformance:** Produces compliant EPUB 3.3 publications (`version="3.0"`) with optional legacy NCX support for maximum reading system compatibility.
- **Clean Normalization:** Sanitizes HTML to well-formed XHTML, strips scripts and active styling, collapses junk markup, and injects consistent base typography.
- **Deterministic & Safe:** Robust link resolution, path confinement, deterministic builds, and safe error handling.

## Installation

### CLI Tool

```bash
cargo install wdconv-cli
```

### Library Dependency

Add to your `Cargo.toml`:

```toml
[dependencies]
wdconv = "0.1.0-alpha.1"
```

## Quickstart

### CLI Usage

```bash
# Compile a directory into an EPUB
wdconv ./my_book_folder --title "My Book" --author "Jane Doe" -o my_book.epub

# Preview the planned structure without writing files
wdconv ./my_book_folder --title "My Book" --author "Jane Doe" --dry-run
```

### Library Usage

```rust,no_run
use wdconv::{convert_dir, ConvertOptions, SectionPages};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opts = ConvertOptions::builder()
        .title("My Book")
        .author("Jane Doe")
        .language("en")
        .section_pages(SectionPages::All)
        .max_depth(32)
        .build()?;

    let report = convert_dir("input_dir", "output.epub", &opts)?;
    println!(
        "Compiled {} chapters, {} sections, {} warnings",
        report.chapters,
        report.sections,
        report.warnings.len()
    );
    Ok(())
}
```

## Workspace Structure

- `crates/wdconv`: Reusable core library crate.
- `crates/wdconv-cli`: Command-line interface executable (`wdconv`).

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

