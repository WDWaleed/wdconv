# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

_Nothing yet._

## [2.0.0] - 2026-12-07

Horizon 3 complete (`v2.0.0`, tag `h3-exit`). Ecosystem release adding Typst/AsciiDoc/Jupyter readers, C99 ABI (`wdconv-ffi`), Python (`pyo3`) and Node.js (`napi-rs`) bindings, Pandoc comparison benchmarks, Feature-Gap Matrix, and dual `MIT OR Apache-2.0` licensing.

### Added

- **M25 (`e78512b`, `db83804`, `18271c2`):** Added read-only Typst markup reader (`TypstReader` via `typst-syntax = "0.13.1"`):
  - Parses `.typ` / `.typst` headings, paragraphs, emphasis/strong/code, bullet/numbered/term lists, labels/refs, literal `#link`/`#image`/`#table`/`#figure`/`#quote`/`#footnote` calls, and Typst math (`$...$`) into IR without evaluating Typst code.
  - Enforces non-evaluation blockade (`"typst-eval-unsupported"` diagnostics on `#let`, `#set`, `#show`, `#import`, `#include`, `#for`, `#while`, `#if`, `#eval`, `#read`, etc.), `Limits::max_nesting` depth cap, URL scheme allow-list, root-confined `#image` resolution, and `RawPolicy`.
  - Registered `TypstReader` in `ReaderRegistry::with_defaults()`, added `"typ"` / `"typst"` to `SOURCE_EXTS`, wired `-f` / `--from <FORMAT>` in `wdconv-cli` and `ConvertOptions::input_format`, and added `fuzz/fuzz_targets/typst_reader.rs`.
- **M26 (`7e1a03b`, `f5f92c3`, `6bb3f28`):** Added AsciiDoc reader (`AsciiDocReader` for `.adoc`, `.asciidoc`, `.asc`):
  - Implemented state-machine parser for AsciiDoc book subset: document header (`= Title`, author/revision, `:attr: value`), headings (`=`..`======`), `[source,lang]`/`----`, literal/verse/quote/example blocks, admonitions (`NOTE:`/`TIP:`/`IMPORTANT:`/`WARNING:`/`CAUTION:` and `[NOTE]`..`[CAUTION]` blocks), nested bullet/ordered lists, description lists (`term:: def`), pipe tables (`|===`), inline formatting, `image::`, `<<xref>>`, `++++` passthrough (`RawPolicy`), and `[stem]`/`stem:[...]` math.
  - Added bounded `{name}` attribute substitution (max depth 8, `max_file_bytes` cap), safe `ifdef::`/`ifndef::` conditionals (document attributes only), and R-7 `include::` confinement (canonicalized root check, symlink rejection, cycle detection, `max_include_depth`, `lines=`/`tag=` filters).
  - Added `[input]` config keys `asciidoc_allow_includes` and `asciidoc_max_include_depth`, registered `AsciiDocReader` in `ReaderRegistry::with_defaults()`, added `"adoc"`/`"asciidoc"` to `SOURCE_EXTS`, and added `fuzz/fuzz_targets/asciidoc_reader.rs`.
- **M27 (`f2b2d81`, `4d6fb45`, `00003d0`):** Added Jupyter Notebook reader (`IpynbReader` for `.ipynb`, nbformat v4):
  - Parses markdown cells (delegated through `read_markdown` with `attachment:` image resolution), code cells tagged with kernel language, and raw cells gated by `RawPolicy`.
  - Extracts cell `outputs` (`stream`, `execute_result`, `display_data`, `error`) with ANSI CSI/OSC escape stripping, `RawPolicy`-gated `text/html` (sanitized via `read_html` when allowed), and bounded base64 image extraction into `AssetStore` (`Limits::max_image_bytes` checked prior to decoding).
  - Enforces `Limits::max_nesting` on JSON depth and `input.ipynb_max_output_bytes` (default `4 MiB` per output / `16 MiB` aggregate), registered `IpynbReader` with `{"cells"`/`"nbformat"` sniffing, added `"ipynb"` to `SOURCE_EXTS`, and added `fuzz/fuzz_targets/ipynb_reader.rs`.
- **M28 (`fcc5b3e`, `eda4a78`, `dc06b5b`):** Added pure-Rust in-memory conversion API and C ABI (`wdconv-ffi`):
  - Added `MemoryChapter`, `MemoryAsset`, `MemoryProvider`, `InMemoryOptions`, `InMemoryOutput`, and `wdconv::v2::convert_in_memory` (`#![forbid(unsafe_code)]` preserved in `wdconv`), matching filesystem `convert()` byte-for-byte.
  - Added `crates/wdconv-ffi` (`cdylib`, `staticlib`, `rlib`) with all `unsafe` isolated strictly inside `src/ffi.rs` (`#![deny(unsafe_op_in_unsafe_fn)]`, `catch_unwind` on all entry points, pointer/UTF-8 validation, thread-local `wdconv_last_error`).
  - Generated `crates/wdconv-ffi/include/wdconv.h` via `cbindgen.toml`, added `crates/wdconv-ffi/tests/c_smoke.c` and `tests/ffi_safety.rs`, and added the Miri + ASan + C smoke CI job in `.github/workflows/ci.yml`.
- **M29 (`c04cf4a`, `6bd4a4a`):** Added native Python (`pyo3`) and Node.js (`napi-rs`) bindings:
  - Added `bindings/python/` (`pyo3` 0.24 with `abi3-py39`, `maturin`, `#![forbid(unsafe_code)]`, GIL release via `py.allow_threads`, `WdconvError`, `ConvertSummary`, `wdconv.pyi` type stubs, and `tests/test_wdconv.py`).
  - Added `bindings/node/` (`napi` 2.x + `napi-derive`, `#![forbid(unsafe_code)]`, async `Task` and sync `convert`/`convertSync`/`convertBytes`/`convertBytesSync`, `index.d.ts` TypeScript definitions, and `tests/wdconv.test.mjs`).
  - Wired Python (`maturin` + `pytest`) and Node.js (`node --test`) jobs in `.github/workflows/ci.yml`.
- **M30 (`ccb001d`, `a0f3aa9`):** Added Horizon 3 reader budgets, fair Pandoc comparison harness, and Feature-Gap Matrix:
  - Extended `bench/gen` to generate deterministic `markdown`, `typst`, `asciidoc`, and `ipynb` (with base64 PNG plots) corpora, and measured 500- and 1,000-chapter Peak RSS & timing budgets (`[workload.h3_m30.*]` in `bench/budgets.toml`) via `bench/measure_h3_budgets.py`.
  - Added `bench/pandoc_compare.py` comparing `wdconv 1.0.0` against pinned `pandoc 3.8.3` (with `--toc`, `--resource-path`, and `--standalone` parity) across Markdown → EPUB/DOCX/LaTeX/Single-HTML, AsciiDoc → EPUB, and Jupyter → EPUB at 50/500/1,000 chapters (3.76×–26.09× speedup, 12.08×–56.23× lower Peak RSS; EPUBCheck 5.1.0 clean for `wdconv` across all tested EPUBs).
  - Published `docs/feature_matrix.md` (Readers × Writers × Extensions × Filters × Bindings and explicit Out-of-Scope non-goals) and appended measured results to `docs/benchmarking.md` §11.

### Changed

- **M31.0 (`5c006a2`):** Relicensed the workspace and language bindings (`wdconv`, `wdconv-ffi`, `bindings/python`, `bindings/node`) from `AGPL-3.0-only` to `MIT OR Apache-2.0` (`LICENSE-MIT` and `LICENSE-APACHE`).
- **M31.1 (`56c93ba`, `5d017e0`):** Synced all workspace crate manifests, `bindings/python/Cargo.toml`, `bindings/node/Cargo.toml`, `bindings/node/package.json`, and `Cargo.lock` to `2.0.0`.
- **M31.2 (`aacbf95`):** Rewrote `README.md` with Horizon 3 positioning, CLI/Python/Node/C/Rust quick-starts, and measured M30 Pandoc comparison figures.
- **M31.3–M31.4:** Completed Horizon 3 independent architecture & security re-audit (`docs/wdconv_architecture_v2/CHANGES_v2.md` §8), manual runbook (`docs/manual_testing/horizon_3.md`), packaging dry-run, and `v2.0.0` / `h3-exit` release gates.

### Security

- **M25.0a (`11b675f`):** Upgraded `wasmtime` from `34.0.2` to `50.0.3` (`>= 50.0.2`) in `Cargo.toml` / `Cargo.lock` and dropped the unused `"component-model"` feature (retaining `["cranelift", "runtime"]`), resolving 27 `wasmtime` security advisories.
- **M25.0b (`4dd4fbd`):** Upgraded `zip` from `2.6.1` to `9.9.0` (`>= 9.0.5`) in `Cargo.toml` / `Cargo.lock`, resolving RUSTSEC-2026-0548 (path confusion in `ZipStreamReader`) and RUSTSEC-2026-0545 (AES integrity bypass), and updated `entry.name()` / `file_names()` call sites in `wdconv-readers` and `wdconv` tests for the `Result<Cow<'_, str>, ZipError>` API.

## [1.0.0] - 2026-11-29

Horizon 1 & Horizon 2 complete (`v1.0.0`, tag `h2-exit` at `5cd671c`). First stable multi-format public release; the public API surface — crate entry points, CLI flags/subcommands, and `wdconv.toml` config schema — is now semver-stable, and breaking changes require `v2.0.0`.

### Added (Horizon 2 — M13–M24)

- **M24:** Horizon 2 Audit & Release Sign-Off (`b9db54e`, `5cd671c`):
  - **Independent Architecture & Security Re-Audit**: Verified Horizon 2 milestones (M13–M23)
    against Specs 01–06 and security checklist R-1 through R-8 (with R-7 deferred to Horizon 3
    AsciiDoc reader M26). Confirmed `#![forbid(unsafe_code)]` across all production `src/`
    crates (exceptions limited to `wdconv-testkit` and `crates/wdconv/tests/memory.rs`). Documented
    intentional deviations in `docs/wdconv_architecture_v2/CHANGES_v2.md` §7.
  - **Documentation & Benchmark Refresh (`b9db54e`)**: Updated `README.md` and `docs/benchmarking.md`
    (§10) with measured M22 1k/2k-chapter RSS and M00 differential gate numbers, plus updated
    feature inventory covering DOCX, LaTeX, reverse-EPUB, sandboxed Lua/WASM filters, academic
    cross-references/citations, and new CLI subcommands.
  - **Release Tags (`5cd671c`)**: Applied both `v1.0.0` ("Release v1.0.0 — first stable
    multi-format public API") and `h2-exit` ("Horizon 2 complete: M13–M24 all gates passed")
    annotated tags on the closing commit after clean `cargo clippy --workspace --all-targets -- -D
    warnings`, `cargo test --workspace`, and M00 differential runner `[GATE PASSED]`.

- **M23:** CLI Project, Filter & Diagnostic Subcommands (`e789858`, `932a283`, `f9c90ba`, `2b488c9`):
  - **`wdconv doctor` (`crates/wdconv-cli/src/doctor.rs`)**: Probes external publishing tools —
    EPUBCheck (binary or `java -jar` via `EPUBCHECK_JAR` / `epubcheck-5.1.0/epubcheck.jar`),
    Typst, Pandoc, and LuaLaTeX — prints a GitHub-flavored Markdown status table (`| Tool | Status | Version |`), and exits `0`.
  - **`wdconv filter test <FILE>` (`crates/wdconv-cli/src/filter_test.rs`)**: Executes a `.lua`
    or `.wasm` filter against a synthetic IR sample via `wdconv::v2::test_filter_on_sample` and
    prints an LCS-based line diff of the IR before and after mutation.
  - **`wdconv build` (`crates/wdconv-cli/src/build.rs`)**: Project-mode compilation reading
    `wdconv.toml` from `--dir` (default: cwd) or `--config`, supporting `--to`, `-o/--output`,
    `--force`, and `-j/--jobs` overrides without requiring positional arguments.
  - **CLI Ergonomics & Auto-Routing**: Made `INPUT_DIR` optional (`Option<PathBuf>`) to coexist
    with subcommands while preserving legacy `wdconv <dir> -t ... -a ...` usage. Automatically
    routes `.typ`/`.typst`/`.json`/`.pandoc`/`.docx`/`.tex`/`.latex`/`.html`/`.htm`/`.md`/`.markdown`
    output extensions and `.docx`/`.epub` archive inputs to the v2 pipeline without requiring `--v2`.
  - **CLI Smoke Tests (`crates/wdconv-cli/tests/cli_smoke.rs`)**: 5 integration tests covering
    `doctor`, `filter test` (valid Lua diff + missing file error), and `build` (success + missing
    config error).

- **M22:** Large-Corpus Validation & Honest Per-Class Budgets (`37ee603`, `50f0f32`):
  - **1k & 2k Chapter Corpus Generation**: Generated 1,000- and 2,000-chapter corpora (1,000
    words/chapter) via `bench/gen` across three workload classes: `epub_plain` (6.24 MB /
    12.49 MB), `epub_assets` (50/100 embedded PNGs, 6.78 MB / 13.57 MB), and `docx`.
  - **Measured RSS & Linear Budget Envelopes (`bench/budgets.toml`)**: Measured Windows peak RSS
    (`PeakWorkingSetSize`) and wall time with Lua filters disabled vs. enabled, fitting per-class
    `base_mb + slope_mb_per_corpus_mb * corpus_mb` budgets instead of a single universal memory cap:
    - `epub_plain`: 8.62–9.22 MB (1k) / 10.22–11.11 MB (2k); budget `8.0 + 0.35 * MB` (max 12.0 / 15.0 MB).
    - `epub_assets`: 8.73–9.46 MB (1k) / 10.37–11.13 MB (2k); budget `8.5 + 0.30 * MB` (max 12.0 / 15.0 MB).
    - `docx`: 27.00–28.00 MB (1k) / 48.00–48.80 MB (2k); budget `8.0 + 3.60 * MB` (max 35.0 / 60.0 MB, reflecting monolithic `word/document.xml` assembly).
  - **Differential Regression Gate**: `bench/diff/runner.py` verified `[GATE PASSED]` across all
    6 baseline corpora (`unicode-names`, `rtl`, `nested-deep`, `hostile`, `images-500`, `text-1000`)
    with peak RSS 5.88–8.40 MB and 0 EPUBCheck 5.1 errors or warnings.

- **M19:** Sandboxed WASM Filters — ABI, SDK & Host Runtime (`f1c97f3`, `417ceb3`, `d8c0676`, `15b0d24`):
  - **Target-Agnostic SDK (`crates/wdconv-filter-sdk`)**: `#![no_std]` (`extern crate alloc`)
    crate defining typed IR mirror types (`AbiNode`, `AbiItem`, `AbiTag`, `AbiAtom`, `AbiAttr`,
    `AbiCitationData`, etc.) and a deterministic little-endian binary codec (`codec::encode_nodes` /
    `decode_nodes` with `WDF1` magic, `ABI_VERSION = 1`, `MAX_ABI_DEPTH = 256`, and
    `wdconv_abi_version() -> u32`), compiling on host without requiring a `wasm32` target.
  - **WASM Host Runtime (`crates/wdconv-wasm`)**: Powered by `wasmtime 34` (`34.0.2`, `cranelift`,
    `runtime`, `component-model`; `rmp-serde 1.3` in dependencies). Enforces `StoreLimits` (32 MiB
    memory ceiling, 10 instances, 2 memories, 2 tables), instruction fuel metering
    (`DEFAULT_FUEL_LIMIT = 10_000_000`), epoch-interruption watchdog (`DEFAULT_TIMEOUT = 2s`), and
    startup `wdconv_abi_version()` verification. No WASI is linked — zero filesystem or network access.
  - **Pipeline Integration & Adversarial Security Suite (`crates/wdconv/tests/v2_wasm.rs`)**:
    Wired `WasmFilter` into the `[[filters]]` pipeline chain alongside `LuaFilter`. Added 5 tests
    verifying WASI filesystem escape rejection, network import rejection, deterministic fuel-exhaustion
    trapping, 32 MiB memory-growth enforcement, and cross-run determinism.

- **M18:** Sandboxed Lua 5.4 Filters (`862472c`, `3749c5d`, `2a4b186`, `f528c81`):
  - **Sandboxed Lua VM (`crates/wdconv-lua`)**: `mlua 0.10` (`lua54`, `vendored`) configured with
    `StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8` and safe base globals, explicitly
    clearing `dofile` and `loadfile` to `nil` and omitting `io`, `os`, `package`, and `debug`.
    Installs `install_redos_guard` wrapping `string.{find,match,gmatch,gsub}` to reject patterns
    with `>= 4` quantifiers on subjects `> 16` bytes before entering uninterruptible C matching.
  - **Zero-JSON In-Process Tree Mutation (`tree.rs`)**: Implements `Filter` directly over
    `wdconv_ir::Document<'a>` with Pandoc-compatible element handlers (`nil` unchanged, node replace,
    array splice, `{}` delete) and post-filter tree balance/nesting re-validation.
  - **Memory Cap, Watchdog & Pipeline Integration**: Enforces 32 MiB VM memory ceiling and a 2s
    watchdog thread + VM instruction hook interrupting infinite loops. Wired into `crates/wdconv/src/v2/pipeline.rs`
    for both the pre-write academic index pass and chapter conversion pass.
  - **Adversarial Security Suite (`crates/wdconv/tests/v2_lua.rs`)**: 6 tests covering ReDoS pattern
    bounding, 32 MiB `string.rep` memory bomb rejection, infinite-loop watchdog interruption,
    `io`/`os`/`package`/`debug` escape blocking, `-j1` vs `-jN` determinism, and end-to-end
    Pandoc-compatible pipeline mutation.

- **M21:** CSL Citations & Bibliography (`0c5065f`, `eead1f9`, `35b9831`, `5443e8d`, `cfa7987`):
  - **CSL Engine (`crates/wdconv-academic/src/bib.rs`)**: `BibResolver` backed by `hayagriva 0.8`
    and `citationberg 0.5`, loading BibLaTeX/BibTeX (`.bib`) and Hayagriva YAML bibliographies,
    built-in CSL styles (default `"chicago-author-date"`) or explicit `.csl` files, and configuring
    `academic.citation_style` and `academic.placement` (`"book"` | `"chapter"`) in `wdconv.toml`.
  - **Resolution, Disambiguation & Placement**: Formats `Normal`, `SuppressAuthor` (`[-@key]`),
    and `AuthorOnly` citation clusters; automatically disambiguates same-author same-year entries;
    emits `"citation-unknown"` diagnostics for missing keys; renders sorted bibliography chapters
    (`"book"`) or per-chapter reference sections (`"chapter"`) across EPUB, HTML (`docsite` and
    `single-html`), and Typst pipelines.
  - **Integration Tests (`crates/wdconv/tests/v2_citations.rs`)**: 4 tests covering author-date and
    suppressed-author citations across writers, disambiguation + unknown-key diagnostics,
    per-chapter placement, and `-j1` vs `-jN` determinism.

- **M20:** Cross-Chapter References (`23b0d58`, `b756407`, `5fd0ade`, `d85b18c`, `fb5e332`):
  - **Index & Counter Engine (`crates/wdconv-academic/src/crossref.rs`)**: `CrossRefMap`,
    `CrossRefEntry`, and `CrossRefMapBuilder` with independent monotonic global counters per prefix
    (`fig:` → `Figure`, `tbl:` → `Table`, `eq:` → `Equation`, `lst:` → `Listing`).
  - **Pre-Write Index Pass & Writer Resolution**: Inserted `build_academic_indices` between
    planning and writing in `pipeline.rs` using `ChapterProvider::with_chapter`. Wired
    `crossref: Option<Arc<CrossRefMap>>` into `EpubOptions`, `HtmlOptions`, `TypstOptions`,
    `DocxOptions`, and `LatexOptions`, resolving internal cross-chapter links and emitting
    `"cross-ref-unresolved"` warnings with `??` fallback when unresolved in XHTML/EPUB/HTML.
  - **Integration Tests (`crates/wdconv/tests/v2_crossref.rs`)**: 3 tests verifying cross-chapter
    label resolution, independent per-kind counter progression, unresolved diagnostics, and determinism.

- **M17:** Reverse-EPUB 2/3 Reader (`08937f1`, `ba4c0c9`, `2672354`, `1901a95`):
  - **Container, OPF & Navigation Parsing (`crates/wdconv-readers/src/epub.rs`)**: Parses
    `META-INF/container.xml`, OPF `<metadata>`/`<manifest>`/`<spine>`, and EPUB 3 `nav.xhtml`
    hierarchies with automatic fallback to EPUB 2 `toc.ncx`. Skips fixed-layout / pre-paginated
    items with an `"epub-fixed-layout-skipped"` diagnostic.
  - **Spine Streaming & Archive Safety (`crates/wdconv-readers/src/archive.rs`)**: Streams spine
    XHTML through `read_html_with_resolver`, registers manifest assets into `AssetStore`, and
    enforces R-5/R-6 archive guards (`MAX_COMPRESSION_RATIO = 100` above 1 MiB, entry count limits,
    bounded entry reads, path-traversal/drive-prefix rejection, and symlink skipping).
  - **Multi-Chapter Planning & Tests (`crates/wdconv/tests/v2_epub.rs`)**: Updated
    `plan_chapters()` to unpack `.epub` OPF spines into `Vec<ChapterEntry>` for EPUB-to-any
    conversion; added 3 tests covering EPUB→IR→EPUB round-trips, EPUB 2 NCX ingestion, fixed-layout
    skipping, and zip-bomb rejection.

- **M15:** Streaming DOCX Reader (`7018034`, `a48f152`, `b4400b0`, `8037dfa`, `dcf65e5`, `ee6c4b9`, `c5a44b8`, `418c2ef`, `8365d49`):
  - **Archive Security & Package Parsing (`crates/wdconv-readers/src/docx.rs`)**: Enforces R-5
    uncompressed byte caps (`max_entry_bytes * 4`, ratio limit 100 above 1 MiB) and R-6 safe path
    validation (`is_safe_archive_path`, symlink skip). Parses `word/styles.xml`, `word/numbering.xml`,
    and `word/footnotes.xml`, normalizing media targets in `word/_rels/document.xml.rels`.
  - **Body Streaming, Tables, Tracked Changes & OMML**: Iterative `quick-xml` parser on
    `word/document.xml` with nesting depth pre-scan, adjacent identical-run merging, `<w:tbl>` with
    `<w:gridSpan>`, configurable tracked-change handling (`input.docx_tracked_changes = accept |
    reject | ignore`), and `<m:oMath>` / `<m:oMathPara>` ingestion into `Atom::Math`.
  - **Binary Pipeline Dispatch & Tests**: Added `"docx"` to `SOURCE_EXTS` and binary dispatch in
    `FsProvider` bypassing text encoding detection (`decode()`/`chardetng`). Added round-trip and
    hostile-archive pipeline tests in `crates/wdconv/tests/v2_docx.rs` plus `fuzz/fuzz_targets/docx_reader.rs`.

- **M14:** LaTeX Writer (`69229b0`, `a2638bd`, `5b742cf`, `500887c`, `fc97e88`):
  - **Escaping & Preamble (`crates/wdconv-writers/src/latex.rs`)**: `latex_escape` escapes all 15
    LaTeX special characters (`\`, `{`, `}`, `$`, `&`, `#`, `^`, `_`, `%`, `~`, `<`, `>`, `|`, `"`,
    `` ` ``) and breaks TeX `--`/`---` ligatures (`{}-`). Generates configurable preamble
    (`output.latex.class`, default `"article"`) loading `inputenc`, `fontenc`, `booktabs`, `amsmath`,
    `graphicx`, `ulem`, and `hyperref`.
  - **Document Mapping & Escapes**: Maps headings (`\section`.. or `\chapter` for book class),
    `booktabs` tables (`\toprule`/`\midrule`/`\bottomrule`), verbatim code blocks (neutralizing
    `\end{verbatim}` breakouts), multi-footnote counter synchronization (`\footnotemark{}` +
    `\footnotetext{}`), verbatim `Atom::Math` passthrough, `\cite`/`\citealt`/`\citeauthor`,
    `\label{...}` anchors, `\hyperref[target]{...}` internal links, and R-2 URL allow-listing.
  - **Pipeline Integration & Tests (`crates/wdconv/tests/v2_latex.rs`)**: Registered `LatexWriter`
    in `WriterRegistry` and `Format::Latex` (`--to latex|tex`, `.tex` extension); verified with 4
    integration tests including an optional `lualatex` compiler oracle gate.

- **M13:** ECMA-376 DOCX Writer (`04714d7`, `e3ea0e4`, `9f83d7e`, `d4caf49`, `e63f6b1`, `9e4b1a7`, `b58c7cd`):
  - **Package & Typography (`crates/wdconv-writers/src/docx.rs`)**: Streams valid OOXML `.docx`
    ZIP archives (`[Content_Types].xml`, `_rels/.rels`, `word/_rels/document.xml.rels`,
    `word/styles.xml`, `word/numbering.xml`, `word/footnotes.xml`, `word/media/`) via
    `zip::ZipWriter` (`Deflated`) directly to `&mut dyn WriteSeek`.
  - **Rich Content & Academic Features**: Emits `Heading1`–`Heading6`, inline runs (`<w:b/>`,
    `<w:i/>`, underline, strike, sub/superscript, `CodeChar`), code blocks, `<w:tbl>` with
    `<w:gridSpan>` and `<w:jc>` column alignments, footnotes, OMML math (`<m:oMath>` /
    `<m:oMathPara>` via `wdconv_academic::math::latex_to_omml`), embedded media relationships, and
    R-2 unsafe URL neutralization.
  - **Pipeline Integration, Tests & Fuzzing**: Registered `DocxWriter` in `WriterRegistry` and
    `Format::Docx` (`--to docx`, `.docx` extension) with `output.docx.toc` config; verified with 12
    writer integration tests in `crates/wdconv/tests/v2_docx.rs` and `fuzz/fuzz_targets/docx_writer.rs`.

- **M16:** Deterministic Syntax Highlighting (`3c3a4db`, `1b01283`, `015f035`, `6b98191`):
  - **Syntect Engine (`crates/wdconv-writers/src/highlight.rs`)**: Added `syntect 5.2`
    highlighting (`highlight_code` / `highlight_css`) emitting classed `syn-*` HTML `<span>`
    elements and deterministic theme CSS (default `"InspiredGitHub"`), configurable via
    `output.highlight` and `output.highlight_theme`.
  - **64 KB Block Size Cap & Integration**: Enforces `MAX_HIGHLIGHT_BYTES` (64 KB), falling back
    to escaped unhighlighted `<code>` with a `"highlight-too-large"` diagnostic in `xhtml.rs`;
    appends theme CSS in `epub.rs`. Verified in `crates/wdconv/tests/v2_epub.rs` (>10 languages,
    size-cap diagnostic, config disable, and cross-run determinism).

### Changed (Horizon 2)

- **CLI `INPUT_DIR`**: Changed from required `PathBuf` to `Option<PathBuf>` in `crates/wdconv-cli/src/cli.rs`
  so `doctor`, `filter test`, and `build` operate cleanly without a positional directory argument.

### Fixed (Horizon 2)

- **DOCX Reader (`418c2ef`)**: Normalized relationship media target paths before lookup in `word/_rels/document.xml.rels`.
- **DOCX Writer (`b58c7cd`)**: Applied `Tag::Table` column alignments to Word `<w:jc>` paragraph properties.
- **LaTeX Writer (`fc97e88`)**: Synchronized `\addtocounter{footnote}` / `\stepcounter{footnote}` for multi-footnote chapters.
- **CLI Auto-Routing (`2b488c9`)**: Auto-routed `.docx`/`.tex`/`.html`/`.md` output paths and `.docx` input paths to the v2 pipeline without requiring `--v2`.

### Added (Horizon 1 — M02–M12)

- **M12:** Academic Engine Math Hub (`MathTree` & MathML / Typst / OMML Emitters):
  - **Academic Crate Architecture (`crates/wdconv-academic`)**: Created new workspace member dedicated to academic engine
    components adhering strictly to Spec 06 §3 and `#![forbid(unsafe_code)]`.
  - **Typed Math Intermediate Representation (`MathTree` / `MathNode`)**: Implemented high-level structural AST representing
    math formulas: `Row`, `Ident`, `Number`, `Op`, `Symbol` (with Unicode & Typst mappings), `Frac` (with Display/Text/Continued styles),
    `Sup`, `Sub`, `SubSup`, `Root` (square & nth roots), `Delimited` (flexible bracket/paren/brace nesting), `Matrix` (supporting
    `matrix`, `pmatrix`, `bmatrix`, `vmatrix`, `Vmatrix`, `aligned`, `cases`, `array`), `UnderOver` (limits on big operators),
    `Accent` (hat, bar, tilde, vec, dot, ddot), `Styled` (mathbf, mathbb, mathcal, mathit, etc.), `Text`, `Space`, and `Binom`.
  - **LaTeX Math Parser (`math::parse_latex`)**: Recursive descent LaTeX math tokenizer and parser with robust operator and
    command resolution, bracket depth tracking, environment parsing, and graceful error handling.
  - **Three Production Emitters**:
    - **MathML Core (`math::latex_to_mathml`)**: Emits clean `<math display="block|inline">` markup for EPUB 3.3 and Web/HTML formats.
    - **Native Typst Math (`math::latex_to_typst`)**: Emits native Typst `$ ... $` math syntax for PDF and Typst document pipelines.
    - **Office Open XML Math / OMML (`math::latex_to_omml`)**: Emits `<m:oMathPara>` / `<m:oMath>` XML conforming to ECMA-376 for DOCX generation.
  - **Writer Integration & Security Guardrails**:
    - `crates/wdconv-writers/src/xhtml.rs`: Integrated `latex_to_mathml` for `Atom::Math { notation: Latex, .. }`, automatically
      setting `self.has_math = true` (enabling EPUB `properties="mathml"` manifest metadata) with fallback to `<span class="math ...">`
      and `math-unsupported` diagnostic.
    - `crates/wdconv-writers/src/typst.rs`: Integrated `latex_to_typst` for `Atom::Math { notation: Latex, .. }`, protected by
      strict code-injection guards (`#` and `$` rejected from raw math mode to prevent arbitrary Typst macro execution), falling back
      safely to `#raw(...)` literal blocks with `math-typst-rejected` or `math-unsupported` diagnostics.
  - **200-Formula Validation Corpus (`tests/math_corpus_200.rs`)**: 200 real-world scientific formulas across calculus, algebra, physics,
    geometry, probability, and linear algebra:
    - Achieved **200/200 (100.0%)** zero-fallback conversion rate (surpassing the $\ge 95\%$ target).
    - 100% MathML XML validity verified via `quick-xml`.
    - 100% Typst syntax validity verified.
    - 100% OMML XML validity verified via `quick-xml`.

- **M11:** Canonical Markdown Writer (`write_markdown`):
  - **Canonical Markdown Generation (`crates/wdconv-writers/src/markdown.rs`)**: Implemented streaming IR $\to$ Markdown writer
    normalizing ATX headings (`#` through `######`), indented and fenced code blocks with language specifiers, tight vs. loose lists,
    GFM pipe tables with column alignment, Pandoc footnotes (`[^label]: content`), blockquotes, GitHub-style callouts (`> [!NOTE]`),
    inline formatting (`*em*`, `**strong**`, `~~strike~~`, `^super^`, `~sub~`), smart quote ASCII normalization, and math blocks (`$$...$$`, `$..$`).
  - **Documented Lossy Node Inventory (`MARKDOWN_LOSSY_NODES`)**: Formalized and documented explicit lossy mappings for IR structures
    that cannot round-trip losslessly to Markdown: Callouts ($\to$ BlockQuote), Ruby text ($\to$ base text), Table colspans/rowspans
    ($\to$ linear pipe cells), Figure short-captions, non-Markdown raw content under `RawPolicy::Strip`, Table captions ($\to$ trailing paragraphs),
    and Underline/SmallCaps ($\to$ Pandoc attribute spans).
  - **Pipeline & Registry Integration**: Added `MarkdownWriter` to `WriterRegistry::with_defaults()`, enabled `Format::Markdown` in
    `crates/wdconv/src/v2/pipeline.rs` with `--to markdown|md|commonmark` and `.md`/`.markdown` extension auto-resolution, and added
    automatic asset copying to `<out_dir>/images/` with image URLs rewritten to `images/<name>`.
  - **Idempotence & Quality Test Suite (`crates/wdconv/tests/v2_markdown.rs`)**: 10 comprehensive tests verifying:
    - Pure in-memory IR idempotence (`md -> IR1 -> md1 -> IR2 -> md2 -> IR3` asserting `md1 == md2` and `IR2 == IR3`),
    - End-to-end multi-pass pipeline corpus idempotence on all supported Markdown constructs,
    - Byte-for-byte determinism across repeated executions,
    - Documented lossy node inventory validation,
    - Injection safety against malicious characters in YAML front-matter,
    - Asset directory extraction into `images/`,
    - Multi-chapter horizontal rule (`---`) separation.
  - **Quality Gates**: All 10 tests in `v2_markdown`, all 6 PDF integration tests (`v2_pdf`), all workspace tests, clippy (`-D warnings`),
    and differential baseline diff runner pass 100% clean.

- **M10:** HTML Docsite + Single-Page Writer (`minijinja`):
  - **Multi-Page Chunked Docsite Writer (`write_docsite`)**: Implemented complete multi-page HTML docsite output generator
    producing `index.html`, `ch0000.html`, `ch0001.html`, responsive sidebar with full collapsible/nested table of contents,
    previous/next chapter navigation links, header with theme toggle (supporting light/dark modes via `data-theme` attribute
    and `localStorage` persistence), and mobile drawer navigation.
  - **Single-Page Standalone HTML Writer (`write_single_html`)**: Implemented standalone single-page HTML generator with
    embedded default and user custom stylesheets, full document-level TOC linking to internal fragment anchors (`#ch0000`, etc.),
    sequential chapter section stitching with unique IDs, and inter-chapter link rewriting to local fragments (`#ch0001` or heading auto-ids).
  - **Vendored Offline Client-Side Search (`search.js` + `search_index.js`)**: Pure zero-dependency client-side search engine querying
    a statically generated `window.WDCONV_SEARCH_INDEX` array. Circumvents CORS restrictions when opening via `file:///` protocols
    while working identically on HTTP servers. Provides title and body word-match scoring, context snippet extraction, and keyboard navigation.
  - **Safe `minijinja` Templating**: Integrated `minijinja 2.24` with bounded execution fuel (`set_fuel(Some(50_000))`) to protect
    against template recursion loops, strict HTML autoescaping enabled workspace-wide, with `| safe` strictly restricted to
    writer-rendered `content_html` and embedded CSS stylesheets.
  - **Deterministic Pipeline Integration & Asset Handling**: Supported `Format::Docsite` (directory output with atomic rename) and
    `Format::SingleHtml` (single-file output with sibling `assets/` directory) via `--to docsite|single-html|html` and file extension resolution.
  - **Quality Gates & Test Suite**: Added comprehensive integration test suite (`tests/v2_html.rs`) verifying docsite structural validity,
    automated 0-broken-link crawling (crawling all `<a>`, `<img>`, `<link>`, and `<script>` targets), byte-for-byte determinism
    across repeated builds, template injection safety (autoescaping malicious script tags and Jinja syntax in titles/authors), and
    offline search index parsing. All workspace tests, PDF tests, clippy (`-D warnings`), and differential baselines pass 100% clean.

- **M09:** Publication-Level Input + Full Config (`split_level`, `extends`, `expand_env`):
  - **Full Config Schema (`crates/wdconv/src/v2/config.rs`)**: Implemented complete Spec 01 §5 schema with strict
    `#[serde(deny_unknown_fields, default)]` rejection of unknown keys across all tables: `[book]`, `[build]`, `[input]`,
    `[output]` (`epub`, `pdf`, `html`), `[academic]`, `[[filters]]`, and top-level `extends`.
  - **Config Inheritance (`extends`)**: Multi-level configuration inheritance with canonical cycle detection (`HashSet<PathBuf>`),
    recursion depth limit of 16, child-over-base field overrides, vector replacement, sub-table field merging, and automatic
    re-basing of relative paths (`cover`, `css`, `bibliography`, `csl`, filter `path`) to absolute paths.
  - **Environment Variable Expansion (`expand_env`)**: Expands `${VAR}`, `${VAR:-default}`, `${VAR:=default}`, `$VAR`,
    and literal `$$` escaping in raw TOML before parsing; reports missing variables without defaults as structured errors.
  - **Single Large File Splitting (`plan_split_file`)**: Automatically splits single Markdown files at ATX headings $\le split\_level$,
    ignoring code fences and front matter, preserving preface content as Chapter 0 when present, maintaining heading hierarchy
    to assign TOC parent directories, and recording `ChapterEntry::byte_range: Some((start, end))`.
  - **Memory-Bounded Slicing (`FsProvider`)**: In split mode, slices only the specified byte range per chapter during streaming,
    strictly maintaining Invariants I-1 and I-2 ($O(\text{largest chapter})$ peak heap).
  - **TOC Hierarchy Parity**: Updated `build_toc` in EPUB writer to nest split sub-chapters cleanly into parent section headings,
    producing identical TOC trees and manifests between split single-file manuscripts and hand-split folder structures.
  - **CLI Options**: Added `--config <FILE>` and `--split-level <N>` flags to `wdconv-cli`.
  - **Quality Gates**: Added golden config test suite (`config_golden.rs`) and split corpus integration test suite
    (`split_level_corpus.rs`). All workspace unit tests, integration tests, PDF tests, clippy (`-D warnings`), and
    differential baseline benchmarks pass 100% clean.

- **M08b:** Markdown Reader Extensions — Citations, Attributes, Deflists, Sub/Superscript:
  - **Pandoc Citation Syntax (`Tag::CiteCluster` / `Atom::Citation`)**: Implemented bracketed clusters `[@doe99; @smith04]`,
    in-text citations `@doe99` and `@doe99 [p. 30; -@smith04, p. 5]`, locators/prefixes/suffixes, author suppression `[-@doe99]`,
    Pandoc key grammar `[A-Za-z0-9_][A-Za-z0-9_:.#$%&+?<>~/-]*` with trailing punctuation stripping, and negative lookback checks
    for email addresses, escaped `\@`, and `@@`.
  - **Pandoc Attribute Blocks (`{#id .class key=val}`)**: Bound inline and block attributes to IR structures:
    images `![alt](url){#fig:1 .wide width=50%}` attached to `Tag::Image`, fenced code blocks ```` ```rust {#lst:main .numbered} ````
    and ```` ``` {.python #lst:py} ```` parsed from info string, inline code `` `code`{#id .class} `` attached to `Atom::Code`,
    display math `$$ E = mc^2 $$ {#eq:id}` wrapped in `Tag::Span { attr }`, and tables with both prefix `Table: ... {#tbl:id}`
    and postfix `: ... {#tbl:id}` captions.
  - **Subscript & Superscript**: Added `~subscript~` (`Tag::Subscript`) and `^superscript^` (`Tag::Superscript`) adhering strictly
    to Pandoc rules: escaped spaces `\ ` unescaped to ` `, rejection of unescaped whitespace, non-empty content constraints,
    leading/trailing whitespace rejection, and backslash escape masking (`\^`, `\~`).
  - **Definition Lists**: Enabled `Options::ENABLE_DEFINITION_LIST` in pulldown-cmark, mapped to `Tag::DefinitionList`,
    `Tag::DefinitionTerm`, and `Tag::DefinitionDef`, with multi-term splitting on soft/hard linebreaks.
  - **Syntax Conformance Test Suite**: Added dedicated 72-case conformance test suite (`crates/wdconv-readers/tests/pandoc_syntax_conformance.rs`)
    covering Pandoc manual examples and edge cases across all four extension domains.
  - **Quality Gates**: All 13 reader unit tests, 72 conformance tests, 8 reader integration tests, full workspace tests,
    PDF pipeline tests, and differential baseline test suite pass with 100% green and zero warnings.

- **M07b:** Typst Compile Step — PDF Output (feature `pdf`):
  - **Hermetic Typst World**: Implements `typst::World` with zero filesystem access (all `World::file` calls return
    `AccessDenied`), zero network access (no package imports), and bundled-only fonts from `typst-assets 0.13.1`
    (Libertinus Serif, New Computer Modern, New Computer Modern Math, DejaVu Sans Mono — 17 faces).
  - **PDF Compilation**: Renders the Typst source (produced by M07) through `typst::compile::<PagedDocument>` and
    `typst_pdf::pdf` into standard PDF bytes, surfacing compilation errors as structured `Error::Write` diagnostics.
  - **Deterministic Output**: Fixed `SOURCE_DATE_EPOCH` → `Datetime` conversion (pure integer Gregorian arithmetic,
    no extra crates) is passed to `typst_pdf::PdfOptions::timestamp` for byte-identical PDFs across multiple runs
    with the same epoch value.
  - **Feature-Gated**: Entire PDF stack lives behind `pdf` Cargo feature; default no-features build is unchanged.
    Feature propagates `wdconv-writers/pdf` → `wdconv/pdf` → `wdconv-cli/pdf`.
  - **CLI Integration**: `--to pdf` explicit flag and `.pdf` extension auto-inference route the pipeline through
    `Format::Pdf`. `SOURCE_DATE_EPOCH` env var is read automatically for determinism.
  - **Font Coverage Limitation Documented**: `typst-assets 0.13.1` bundles Latin/math/mono fonts only. CJK, Arabic,
    and Devanagari scripts compile (no panic) but glyphs fall back to empty boxes; full coverage requires additional
    font bundles in a future milestone.
  - **Quality Gates**: 13 unit tests in `wdconv-writers` (font loading, determinism, Latin fixture, RTL tag
    acceptance, hostile file read denial, epoch→Datetime round-trip) + 6 integration tests in `wdconv` (`v2_pdf.rs`)
    covering pipeline smoke, extension inference, determinism, multi-chapter, RTL no-panic, and budget recording +
    3 CLI tests in `wdconv-cli` (`cli.rs`) covering basic output, `--to pdf` flag, and determinism.
    All `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and differential baseline
    gate 100% green.

- **M08:** Parallel Parse and Ordered Commit:
  - **Bounded Worker Pool**: Concurrently parses and renders chapters into memory buffers using `std::thread::scope`,
    `std::sync::mpsc::sync_channel(workers * 2)`, and a worker pool bounded to `min(workers, num_chapters)`.
  - **Strict Ordered Commit**: Single committer commits parsed chapters in sequential plan order to the destination ZIP/stream
    via a reorder buffer (`HashMap<usize, ChapterOutput>`), strictly maintaining deterministic archive and file layout.
  - **Bounded Memory Footprint**: Peak heap memory bounded to $O(\text{workers} \times \text{largest chapter})$,
    independent of total chapter count, verified against memory scaling test harnesses.
  - **Byte-for-Byte Determinism**: Verified byte-for-byte identical output between `-j1` and `-j8` across 100 runs
    with randomized loom-style delay injection for EPUB and 50 runs for Typst.
  - **CLI & Config Integration**: Added `-j / --jobs <N>` CLI flag and `[build] jobs = N` configuration key, defaulting
    to sequential (1) for minimum memory usage, and supporting `0` for core auto-detection.
  - **Thread-Safe Architecture**: Validated `Send + Sync` on `ChapterProvider`, `Report`, and `AssetStore` with zero
    unsafe code (`#![forbid(unsafe_code)]`).

- **M07:** Typst Source Writer and CLI Integration:
  - **Function-Call Typst Emission**: Production-hardened Typst source generation emitting function calls
    rather than bare markup (`#heading`, `#list`, `#enum`, `#terms`, `#table`, `#quote`, `#emph`, `#strong`,
    `#strike`, `#super`, `#sub`, `#underline`, `#smallcaps`, `#raw`, `#image`, `#link`), avoiding whitespace-sensitive
    indentation fragility.
  - **Script Injection Neutralization (S-14, S-15)**: Complete defense against arbitrary code execution in Typst:
    all user text runs escaped via `typst_escape` (protecting `#`, `$`, `@`, backticks, backslashes, etc.),
    all function argument strings escaped via `typst_string`, code blocks emitted as `#raw("...")` literals
    preventing backtick fence breakouts, and Typst-notation math containing `#` or `$` rejected with security diagnostics.
  - **Asset Integration**: Content-addressed images copied to `assets/` relative to `.typ` output and referenced
    via `#image("assets/...", alt: "...")`.
  - **CLI Flags & Auto-Inference**: Added `--raw <strip|escape|allow>` and `--toc` CLI flags. Auto-infers Typst format
    when output file has `.typ` or `.typst` extension without requiring `--to typst` or `--v2`.
  - **Quality & Security Verification**: 6 comprehensive integration tests covering hostile input neutralization,
    structural element verification, TOC control, RTL/language configuration, CLI inference, and optional
    real-compiler compilation when `typst` or `TYPST_PYLIB` is available. Workspace tests, clippy, and differential
    baseline gate 100% green.

- **M06:** EPUB Hardening and Accessibility Features:
  - **Cover Image Pipeline**: Auto-discovery of cover images (`cover.{png,jpg,jpeg,webp,svg,gif}`) in book root,
    explicit `cover` configuration key in `book.toml`, and `--cover <PATH>` CLI option. Injects synthetic
    `text/cover.xhtml` into spine (`linear="no"`), tags manifest cover asset with `properties="cover-image"`,
    and registers `<a epub:type="cover" href="text/cover.xhtml">` in navigation landmarks.
  - **Heading Auto-IDs and Fragment Links**: Headings lacking explicit IDs now automatically receive XML NCName-safe
    IDs generated from heading text slugs (prefixed with `id-` if starting with a digit/punctuation). Unique IDs
    enforced via collision deduplication counters. Internal fragment links (`#...`) are resolved against chapter IDs,
    emitting structured `broken-fragment` warnings when unresolvable.
  - **MathML & SVG Manifest Properties**: Per-chapter detection of SVG and MathML markup (`<svg>`, `<math>`).
    Declares `properties="svg"` and `properties="mathml"` on corresponding chapter items in `content.opf` manifest
    only when valid elements are present, complying strictly with EPUB 3.3 §4.3.4.
  - **Accessibility Metadata**: Full W3C EPUB Accessibility 1.1 / schema.org metadata in `content.opf`:
    `schema:accessMode` (`textual`, `visual`), `schema:accessModeSufficient`, `schema:accessibilityFeature`
    (`tableOfContents`, `readingOrder`, `structuralNavigation`), `schema:accessibilityHazard` (`none`),
    and `schema:accessibilitySummary`.
  - **Navigation Landmarks**: Added `<nav epub:type="landmarks" id="landmarks" hidden="">` in `nav.xhtml`
    pointing to valid spine content documents (`cover` when present, and `bodymatter` for first chapter body).
  - **Validation & Compatibility**: Verified against EPUBCheck 5.1.0 with 0 errors and 0 warnings across all test
    suites and fixtures. Full differential test suite (`bench/diff/runner.py`) passes with clean EPUBCheck results.

- **M05:** Reader/Writer Registries and Pandoc-JSON Adapter:
  - `Reader` trait (`Send + Sync + Debug`) + `ReaderRegistry` in `wdconv-readers`: extension-first
    resolution, content-sniffing fallback, explicit-override support via `resolve(explicit, path, sample)`.
  - `Writer` trait (`Send + Sync + Debug`) + `WriterRegistry` in `wdconv-writers`: explicit-override
    and extension-based resolution with named-choices error reporting.
  - `MarkdownReader` and `HtmlReader` as named `Reader` impls (backward-compatible with existing free
    functions `read_markdown` / `read_html` which remain exported and unchanged).
  - `EpubWriter` and `TypstWriter` as named `Writer` impls wrapping the existing free functions.
  - New crate `wdconv-pandoc`: bidirectional Pandoc AST JSON (pandoc-types 1.23+) ↔ wdconv-ir adapter:
    - `pandoc_to_events()`: iterative Pandoc AST → wdconv-ir event stream (no recursion; handles all
      Pandoc block and inline node types including tables, figures, footnotes, citations, math, divs).
    - `IrToPandoc::convert_events()`: iterative wdconv-ir events → Pandoc AST (frame-stack approach,
      no arena dependency; two-pass for footnote definition table).
    - `PandocReader` implementing `Reader` (sniffs `"pandoc-api-version"` bytes; extensions: `json`,
      `pandoc`, `pandoc-json`, `pandoc.json`).
    - `PandocWriter` implementing `Writer` (streams chapters via event conversion).
    - `UNSUPPORTED_NODES`: explicit inventory of 7 lossy/unsupported node types (Callout, Ruby/RubyText,
      Table ColWidth, TableCell Attr, Figure short-caption, Citation noteNum/hash, LineBreak in Math).
    - 5 tests including live pandoc CLI compatibility round-trip (markdown → Pandoc JSON → IR → Pandoc
      JSON → pandoc CLI → markdown, structural verification).
  - `crates/wdconv/src/v2/`: `Format::PandocJson` variant with `"pandoc-json"` / `"pandoc"` / `"json"`
    aliases; registry-based `FsProvider` dispatch via `ReaderRegistry` and `PandocReader`.
  - `serde_json = "1.0"` added to workspace dependencies.
  - All 5 `wdconv-pandoc` tests pass; `cargo test --workspace` 100% green.

- **M04:** Strangler port of Architecture v2 features:
  - Added `wdconv-assets` crate: Content-addressed asset store with deterministic SHA-256 naming
    (`img_<hash16>.<ext>`), file-backed lazy streaming, and sync access.
  - Added `wdconv-readers` crate: Decoupled Markdown (`pulldown-cmark`) and HTML (`scraper`) readers
    producing fallible IR event streams with URL sanitization and root-confinement asset registration.
  - Added `wdconv-writers` crate: EPUB 3.3 and Typst-source writers consuming IR event streams via
    pull-based `ChapterProvider` with O(largest chapter) peak heap memory.
  - Added `wdconv::v2` module with `convert`, `ConvertOptions`, `plan_chapters`, and `FsProvider`.
  - Added CLI `--v2` and `--to` flags in `wdconv-cli` routing to the v2 pipeline, while leaving
    the shipped v0.1.0 pipeline as the default.
  - Verified v2 memory invariant: 10× input increase (3 MB → 30 MB) yields < 6% peak heap increase
    (2,549 KiB → 2,695 KiB), confirmed by `crates/wdconv/tests/v2_memory.rs`.


  - `wdconv-ir`: Added arena-allocated `MetaValue<'a>` (`String`, `Bool`, `Number`, `List`, `Map`)
    and attached `meta` to `Document<'a>`.
  - Added `Span` and `SourceMap` side table for non-invasive AST/event source location mapping,
    preserving `size_of::<Event>() == 48` bytes.
  - `wdconv-core`: Implemented recursive-descent YAML (`---`) and TOML (`+++`) front-matter parser
    supporting nested maps, nested lists, flow styles, quotes, escapes, full Unicode (Cyrillic, CJK,
    Arabic, Latin diacritics, emoji), and syntax error diagnostics with 1-based line/column numbers.
  - Added chapter vs book metadata precedence helpers and tests: front matter overrides chapter
    heading/stem, while book-level metadata remains immutable. Verified with 13 comprehensive tests.

### Added

- **M02:** Adopted `wdconv-ir`, `wdconv-core`, and `wdconv-testkit` crates into the workspace
  from the Architecture v2 reference implementation. `wdconv-ir` provides the arena-native event
  stream IR (`Event`, `Tag`, `Atom`, `Document`) with verified round-trip identity (3,000
  pseudo-random trees), bounded nesting, no-leak guarantee (arena drop releases everything), and
  `size_of::<Event>() == 48` bytes. `wdconv-core` provides shared error/diagnostic/model types.
  `wdconv-testkit` provides the counting `GlobalAlloc` used by memory regression tests. Workspace
  now carries `forbid(unsafe_code)` workspace-lint with `wdconv-testkit` exempted to `deny`.
  Rust 2024 edition keyword `gen` renamed to `gen_events` in `roundtrip.rs`.

### Changed (Horizon 1 — M01)

- **M01:** `convert_dir` now uses a streaming pipeline (`convert_dir_streaming`) that writes each
  chapter and asset directly into the ZIP archive without accumulating all chapter XHTML strings
  and binary asset payloads in memory at once. Peak heap is now O(largest chapter) independent of
  chapter count: 20 ch → 804 KiB; 200 ch → 1,058 KiB on a 60 KiB-per-chapter corpus (10× corpus,
  only ~31% more peak heap). The original `build_book` + `write_epub` public API is preserved for
  programmatic use. Bounded-scaling invariants are verified by `crates/wdconv/tests/memory.rs`.

## [0.1.0] - 2026-11-08

Initial stable release of `wdconv` and `wdconv-cli`.

### Added

#### Core Library (`wdconv`)

- **Workspace scaffolding** (`wdconv` library + `wdconv-cli` binary crates, Cargo workspace, CI workflow).
- **`ConvertOptions` builder pattern** (`options.rs`): `title`, `author` / `authors`, `language`, `direction`, `section_pages`, `max_depth`, `max_file_count`, `max_file_size`, `max_image_size`, `max_dom_depth`, `overwrite`, `modified`, `identifier`, `identifier_seed`.
- **`Error`, `Report`, and `Warning` types** (`error.rs`, `report.rs`): structured diagnostics with `WarningKind` enum and optional source-file paths.
- **Natural-order recursive directory scanner** (`scan.rs`): numeric prefix sorting, symlink skipping, `metadata.txt` / dot-file filtering, depth cap (default 32), and path confinement verification.
- **Section and chapter planner** (`plan.rs`): sequential output paths (`text/{seq:04}_{slug}.xhtml`), hierarchical TOC tree construction, and cross-document link path-map.
- **HTML document converter** (`convert/html.rs`): BOM detection, `<meta charset>` / `<meta http-equiv>` extraction, and `chardetng` statistical fallback for automatic charset detection; transcodes Latin-1, Shift-JIS, Windows-1252, and other encodings to UTF-8.
- **Strict allow-list XHTML sanitizer** (`xhtml/sanitize.rs`): explicit-stack non-recursive DOM traversal, configurable `max_dom_depth` safety cap, deterministic attribute ordering, XML character validation, `<script>` / `<style>` / `<iframe>` / `<object>` / `<form>` stripping, and `<span>` / `<div>` unwrapping.
- **Empty-body detection**: issues `WarningKind::EmptyChapterBody` and injects an `<h1>` heading when sanitized body content is blank.
- **Missing-alt accessibility warnings**: emits `WarningKind::MissingAltAttribute` for `<img>` elements without an `alt` attribute; decorative empty `alt=""` is exempt.
- **Chapter title extraction** (`xhtml/title.rs`): priority chain `<h1>` › `<h2>` › `<title>` › prettified file stem; automatic `<h1>` heading injection when no heading is present.
- **Content-hashed asset pipeline** (`assets/`): discovers local images, deduplicates by SHA-256, stores at `OEBPS/images/<hash>.<ext>`, gracefully degrades oversized or unreadable assets to fallback alt-text warnings.
- **Internal link rewriting** (`xhtml/links.rs`): maps relative cross-document `href`/`src` to EPUB internal paths; scheme allow-list permits only `http:`, `https:`, `mailto:`; neutralizes `javascript:`, `data:`, `file:`, and `vbscript:`.
- **EPUB 3.3 OPF package** (`epub/opf.rs`): `content.opf` with spine, manifest, Dublin Core metadata, `dcterms:modified`, UUID v4 / v5 identifier generation (`SOURCE_DATE_EPOCH`-aware), and `spine page-progression-direction` for RTL.
- **Navigation documents** (`epub/nav.rs`): XHTML5 `nav.xhtml` with `<ol>` hierarchy and legacy `toc.ncx` NCX fallback for EPUB 2 readers; computed `depth` attribute.
- **Default stylesheet and templates** (`epub/template.rs`): built-in `style.css` and section divider page template; `SectionPages::All` and `SectionPages::None` modes.
- **ZIP packager** (`epub/`): `mimetype`-first uncompressed entry, `META-INF/container.xml`, and deflate-compressed EPUB content via the `zip` crate.
- **Atomic output**: writes to a `.wdconv-tmp-*` tempfile and renames on success; parent directory is created automatically.
- **Right-to-left (RTL) support**: automatic RTL detection from BCP 47 language tag; `dir="rtl"` and language attributes on `nav.xhtml` and chapter documents; `--direction auto|ltr|rtl` CLI flag.
- **BCP 47 language-tag validation**: issues `WarningKind::InvalidLanguageTag` for malformed tags; conversion is non-fatal.
- **Resource limits and DOM/nesting guards**: hard caps on file size, image size, file count, folder depth, and DOM depth; exceeding them raises `Error::ResourceLimitExceeded`.
- **Path confinement**: rejects `../` traversal in input directories, source paths, and TOC targets.
- **Book validation** (`epub/validate_book`): duplicate chapter paths, invalid TOC targets, empty title, and parent traversal are caught before packaging.
- **Programmatic `Book` construction**: `Book::new`, `Chapter::new`, `Metadata::new`, `TocEntry::new` constructors for use outside the directory-scanner pipeline.
- **`write_epub`**: packages an in-memory `Book` into any `Write + Seek` sink.
- **`plan_dir` / `plan_dir_with_report`**: dry-run inspection of planned EPUB structure without writing files.
- **Rustdoc examples and doc-tests** on all public API entry points (`convert_dir`, `build_book`, `plan_dir`, `plan_dir_with_report`, `write_epub`, `version`, `ConvertOptions::builder`, `Book::new`, `Chapter::new`, `Metadata::new`, `sanitize_html`, `extract_chapter_title`).
- **`examples/basic.rs`**: end-to-end runnable example (`cargo run --example basic -p wdconv`).

#### CLI Tool (`wdconv-cli`)

- **`wdconv` binary** backed by `clap`; flags: `--title`, `--author` (repeatable), `--output`, `--language`, `--direction`, `--section-pages`, `--max-depth`, `--max-file-size`, `--max-file-count`, `--max-image-size`, `--force`, `--dry-run`, `--verbose`, `--quiet`.
- **`--dry-run`** prints ASCII-art book hierarchy and planned TOC without writing any files.
- **`SOURCE_DATE_EPOCH`** environment variable for reproducible EPUB builds.
- Coloured console reporter (`ConsoleReporter`) with progress, warnings, and error output.

#### Quality & Tooling

- **Continuous Integration** (GitHub Actions): `fmt`, `clippy -D warnings`, `cargo test --workspace`, `RUSTDOCFLAGS=-D\ warnings cargo doc --no-deps`, MSRV check at `1.85.0`.
- **Property-based testing** with `proptest`: arbitrary HTML input always produces well-formed XML.
- **Comprehensive test fixtures**: `flat`, `volumes`, `nested`, `mixed`, `too_deep`, `images`, `broken_links`, `encodings`, `rtl`, and `empty_body`.
- **Integration test suites**: `plan_fixtures`, `e2e_fixtures`, `xhtml_pipeline`, `rtl_and_language`, `resource_limits`, CLI integration tests.
- **`#![forbid(unsafe_code)]`** and **`#![warn(missing_docs)]`** across the library crate.
- **MSRV**: Rust 1.85.0.

[Unreleased]: https://github.com/wdwaleed/wdconv/compare/v2.0.0...HEAD
[2.0.0]: https://github.com/wdwaleed/wdconv/compare/v1.0.0...v2.0.0
[1.0.0]: https://github.com/wdwaleed/wdconv/compare/v0.1.0...v1.0.0
[0.1.0]: https://github.com/wdwaleed/wdconv/releases/tag/v0.1.0
