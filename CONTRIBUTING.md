# Contributing to `wdconv`

Thank you for your interest in contributing! This document explains the codebase architecture, development workflow, and contribution process.

---

## Architecture Overview

`wdconv` is organized as a Cargo workspace with 10 crates:

| Crate | Role |
|:--|:--|
| `wdconv-core` | Shared error types, resource limits, path utilities |
| `wdconv-ir` | Streaming Intermediate Representation: `Event`, `Tag`, `Atom`, arena allocator |
| `wdconv-assets` | Content-hashed, deduplicating asset store (`&self` API, thread-safe) |
| `wdconv-readers` | Markdown and HTML pull-based readers (lazy, O(1) memory per chapter) |
| `wdconv-writers` | EPUB, PDF (Typst), HTML Docsite, Markdown, and future format writers |
| `wdconv-academic` | Math engine: LaTeX → MathTree → MathML / Typst / OMML |
| `wdconv-pandoc` | Pandoc JSON adapter for differential testing |
| `wdconv` | Public library: pipeline, config, planner, reader/writer registries |
| `wdconv-cli` | `wdconv` binary entry point |
| `wdconv-testkit` | Shared test helpers (temp dirs, IR builders, corpus generation) |

**Key invariants (enforced by tests):**
- `#![forbid(unsafe_code)]` workspace-wide.
- `Event` is `Copy` and `size_of::<Event>() == 48` bytes.
- Writers never hold more than one chapter in memory at a time (pull-based `ChapterProvider`).
- Output is byte-identical for `-j1` and `-jN` on any corpus (`cargo test -p wdconv --test v2_parallel`).

---

## Development Workflow

### Prerequisites

- Rust ≥ 1.85.0 (MSRV)
- Java (for EPUBCheck, optional): `EPUBCHECK_JAR=/path/to/epubcheck-5.1.0.jar`

### Running Tests

```bash
# Full workspace test suite (required before every PR):
cargo test --workspace

# With PDF compilation (requires Typst):
cargo test -p wdconv --test v2_pdf --features pdf

# With the diff harness (requires release build):
cargo build --release -p wdconv-cli
python -u bench/diff/runner.py --expect bench/diff/baseline.json
```

### Linting

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

### Git Workflow & Commit Conventions

- **Linear History & Conventional Commits:** All work on the active branch uses clear, conventional commit subjects: `feat(<scope>): ...`, `test(<scope>): ...`, `fix(<scope>): ...`, `docs(<scope>): ...`, `bench(<scope>): ...`.
- **Atomic Commits (No Monolithic 2k+ Line Diffs):**
  - Break features down into focused, verifiable sub-milestones (~300–600 lines per commit).
  - Every individual commit must compile cleanly (`cargo check --workspace`) and pass unit tests.
  - Never hoard thousands of lines of uncommitted code across multiple crates.
- **Milestone Tracking:** In `MASTER_ROADMAP.md` and the progress trackers, milestones represent shippable increments and may contain multiple atomic commits.

### Adding a New Output Format

1. Add a new file `crates/wdconv-writers/src/<format>.rs`.
2. Implement the `Writer` trait (defined in `crates/wdconv/src/v2/writer.rs`).
3. Register it in `WriterRegistry::with_defaults()`.
4. Add a `Format::<Name>` variant and wire `--to <name>` in the CLI.
5. Add a test file `crates/wdconv/tests/v2_<format>.rs` with at minimum: basic output, determinism, and hostile-input tests.

### Adding a New Input Reader

1. Add a new file `crates/wdconv-readers/src/<format>.rs`.
2. Implement the `read_<format>` free function matching the reader contract (see `docs/wdconv_architecture_v2/03_reader_specifications.md` §1).
3. Register it in `ReaderRegistry::with_defaults()`.
4. The reader MUST satisfy security requirements R-1 through R-5 (see `docs/wdconv_architecture_v2/03_reader_specifications.md` §5).
5. Add a fuzz target in `fuzz/fuzz_targets/<format>_reader.rs`.

---

## Code Conventions

- **Arena allocation**: Chapter-scoped data lives in `bumpalo::Bump`. Do not `Box::new` inside a reader.
- **Error handling**: Use `wdconv_core::Error` for all public errors. Readers return `ReadOutput` with errors as stream items, not panics.
- **Diagnostics**: Use `ctx.report.warn("kebab-case-code", source, message)` — never `eprintln!` or `println!` in library code.
- **Determinism**: Any `HashMap` or `HashSet` that affects output ordering must be replaced with `IndexMap` or sorted before emission.
- **Security**: All user-supplied strings that appear in XML/HTML output MUST be XML-escaped. All file paths MUST be validated against the input root with `wdconv_core::path::confine`.

---

## Pull Request Checklist

Before opening a PR, verify:

- [ ] `cargo test --workspace` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` is clean
- [ ] `cargo fmt --check` passes
- [ ] New tests cover the happy path, error path, and at least one hostile input
- [ ] New format writers have a determinism test
- [ ] New readers have a path-confinement test
- [ ] `CHANGELOG.md` has an entry in `[Unreleased]`
- [ ] If you changed the IR (`wdconv-ir`), confirm `size_of::<Event>()` is still 48 bytes

---

## License

By contributing to `wdconv`, you agree that your contributions will be licensed under the **GNU Affero General Public License v3.0** ([LICENSE](LICENSE)).
