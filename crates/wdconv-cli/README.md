# wdconv-cli

Command-line tool (`wdconv`) that compiles a folder of source documents into a cleanly formatted, valid **EPUB 3.3** publication with an automatically generated, properly nested Table of Contents.

[![Crates.io](https://img.shields.io/crates/v/wdconv-cli.svg)](https://crates.io/crates/wdconv-cli)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](../../LICENSE-MIT)
[![Rust: 1.88.0+](https://img.shields.io/badge/MSRV-1.88.0-orange.svg)](https://www.rust-lang.org)

---

## Installation

Install using `cargo`:

```bash
cargo install wdconv-cli
```

---

## Quickstart

```bash
# Compile a directory into an EPUB
wdconv ./my_book_dir -t "My Book Title" -a "Author Name" -o my_book.epub

# Preview the planned structure without creating an EPUB
wdconv ./my_book_dir -t "My Book Title" -a "Author Name" --dry-run

# Right-to-left language with multiple authors
wdconv ./novel_ar -t "عنوان الكتاب" -a "المؤلف الأول" -a "المؤلف الثاني" -l ar --direction rtl
```

---

## Options and Flags

```text
Usage: wdconv [OPTIONS] <INPUT_DIR> --title <TITLE> --author <AUTHOR>

Arguments:
  <INPUT_DIR>  Folder containing the source files

Options:
  -t, --title <TITLE>              Book title
  -a, --author <AUTHOR>            Author name (repeatable for multiple authors)
  -o, --output <FILE>              Output path (default: ./<slug-of-title>.epub)
  -l, --language <TAG>             BCP 47 language tag [default: en]
      --direction <DIRECTION>      Reading direction [default: auto] [possible values: auto, ltr, rtl]
      --section-pages <POLICY>     Divider page generation [default: all] [possible values: all, none]
      --max-depth <N>              Safety cap on folder nesting [default: 32]
      --max-file-size <BYTES>      Max source file size [default: 52428800]
      --max-file-count <N>         Max total files scanned [default: 10000]
      --max-image-size <BYTES>     Max asset/image size [default: 20971520]
      --force                      Overwrite output file if it exists
      --dry-run                    Print planned structure and TOC without writing files
  -v, --verbose                    Verbose progress and diagnostic output
  -q, --quiet                      Errors only
  -h, --help                       Print help
  -V, --version                    Print version
```

---

## Source Directory Layout

`wdconv` sorts files naturally by numeric prefix:

```text
book_source/
├── 01_preface.html            # -> Chapter: "Preface"
├── 02_part_one/               # -> Section divider: "Part One"
│   ├── 01_chapter_one.html    #   -> Chapter: "Chapter One"
│   └── 02_chapter_two.html    #   -> Chapter: "Chapter Two"
└── 03_afterword.html          # -> Chapter: "Afterword"
```

---

## Minimum Supported Rust Version (MSRV)

This crate requires **Rust 1.88.0** or newer.

---

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](../../LICENSE-APACHE))
- MIT license ([LICENSE-MIT](../../LICENSE-MIT))

at your option.
