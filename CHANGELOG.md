# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- HTML document conversion and decoding pipeline with BOM, `<meta>` tag, and `chardetng` charset detection (`convert/`).
- `FormatConverter` trait and `ConverterRegistry` for extensible document parsing.
- Strict allow-list XHTML sanitizer with non-recursive explicit-stack DOM traversal, DOM depth safety cap, and deterministic attribute ordering (`xhtml/sanitize.rs`).
- Chapter title extraction with priority fallback chain (`<h1>` > `<h2>` > `<title>` > prettified stem) and automatic `<h1>` heading injection for headless chapters (`xhtml/title.rs`).
- Proptest property test suite verifying that arbitrary HTML inputs always produce well-formed XML without panicking.
- Integration test suite validating that all test fixtures sanitize to well-formed XML.
- Natural-order recursive directory scanner (`scan.rs`, `util.rs`) with silent ignore rules, symlink skipping, depth cap (32), and path confinement verification.
- Section and chapter planner (`plan.rs`) assigning sequential output paths (`text/{seq:04}_{slug}.xhtml`), hierarchical TOC tree, and path mappings.
- Support for configurable section divider pages (`SectionPages::All` and `SectionPages::None`).
- `--dry-run` CLI flag printing ASCII book hierarchy tree and planned summary to stdout/stderr.
- Comprehensive test fixtures (`flat`, `volumes`, `nested`, `mixed`, `too_deep`).
- Unit and integration tests for scanner, natural ordering, slugification, planner, and CLI dry-run.
- Workspace scaffolding with `wdconv` library and `wdconv-cli` binary crates.
- Continuous Integration workflow for linting, testing, MSRV checks, and formatting.
- `ConvertOptions`, `Metadata`, `Error`, and `Report` types in `wdconv`.
- Command-line parsing with `clap` and option merging validation in `wdconv-cli`.

